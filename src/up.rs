//! `pot up`: materialize the thread, then hand the terminal to devenv.

use std::fs;
use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::argv;
use crate::clone;
use crate::config::{ConfigError, Manifest, WorktreeBackend};
use crate::exec::{self, Cmd, Exec, Output, Runner};
use crate::plan::{self, ThreadPlan, Worktree};
use crate::progress::Progress;
use crate::wt;

/// Materialize every worktree of the thread, then exec `devenv … up`.
///
/// A dry run still asks worktrunk which branches exist, so the printed switch
/// line is the one the real run would use; it spawns nothing else except the
/// read-only worktree listing that resolves a configured seed thread. Missing
/// canonical clones are reported (and created on a real run) before worktrunk
/// is asked to branch from them.
#[allow(clippy::too_many_arguments)]
pub fn up(
    m: &Manifest,
    profile: &str,
    thread: Option<&str>,
    branch: Option<&str>,
    base: Option<&str>,
    dry_run: bool,
    progress: &Progress,
    runner: &dyn Runner,
    exe: &dyn Exec,
) -> Result<()> {
    let plan = plan::thread_plan(m, profile, thread, branch, base)?;
    let wt = exec::wt_bin();
    let twig = exec::twig_bin();
    let backend = m.stack.worktree_backend;
    let devenv = exec::devenv_bin();
    let config = m.root.join(".pot/worktrunk.toml");
    let mut materialized: Vec<&Worktree> = Vec::new();

    exec::require_wt()?;
    if backend == WorktreeBackend::Twig {
        exec::require_twig()?;
    }
    if !dry_run {
        exec::require_devenv()?;
        require_profile(&plan)?;
        prepare_project(&plan, profile)?;
    }

    // One phase for the thread itself, one per repo, optionally one to seed
    // from another thread, one to hand off to devenv.
    let total = plan.worktrees.len() + 2 + usize::from(plan.seed.is_some());
    progress.phase(
        1,
        total,
        format!(
            "thread \"{}\" on branch {} ({} repo(s))",
            plan.thread,
            plan.branch,
            plan.worktrees.len()
        ),
    );

    for (index, worktree) in plan.worktrees.iter().enumerate() {
        progress.phase(index + 2, total, format!("repo {}", worktree.repo));

        if !clone::is_git_checkout(&worktree.clone) {
            clone::ensure_repo(m, &worktree.repo, progress, runner, dry_run)?;
            if dry_run {
                // The branch cannot exist in a clone that does not exist yet,
                // so print the create form without asking worktrunk.
                let switch = create_cmd(backend, &wt, &twig, worktree, &plan.branch, true, &config);
                println!("{}", exec::shell_join(&switch.argv));
                continue;
            }
        }

        let list = Cmd::new(argv::list_argv(&wt, &worktree.clone, true))
            .with_env("WORKTRUNK_CONFIG_PATH", config.display().to_string());
        let output = match progress.run(
            runner,
            &list,
            format!(
                "repo {}: checking whether {} exists",
                worktree.repo, plan.branch
            ),
        ) {
            Ok(output) => output,
            Err(err) => return Err(spawn_failure(&list, &err, &materialized)),
        };
        if !output.success() {
            return Err(failure(&list, &output, &materialized, None));
        }

        let schema = wt::require_list_schema(&output.stdout, &format!("repo '{}'", worktree.repo));
        let create = match schema.and_then(|()| branch_exists(&output.stdout, &plan.branch)) {
            Ok(exists) => !exists,
            Err(err) => {
                return Err(detail_failure(
                    &list,
                    &materialized,
                    None,
                    format!("{err:#}"),
                ))
            }
        };
        // Twig refuses to create over an existing destination, and a resumed
        // thread already has one. Worktrunk treats that as a switch; for twig
        // the worktree is already the thread, so leave it alone.
        if backend == WorktreeBackend::Twig && worktree.path.is_dir() {
            if dry_run {
                println!("{}", exec::shell_join(&list.argv));
                continue;
            }
            progress.info(format!("repo {}: resuming {}", worktree.repo, plan.branch));
            materialized.push(worktree);
            println!("{} -> {}", worktree.repo, worktree.path.display());
            continue;
        }

        let switch = create_cmd(backend, &wt, &twig, worktree, &plan.branch, create, &config);

        if dry_run {
            println!("{}", exec::shell_join(&list.argv));
            println!("{}", exec::shell_join(&switch.argv));
            continue;
        }

        progress.info(if create {
            format!(
                "repo {}: creating {} from {}",
                worktree.repo, plan.branch, worktree.base
            )
        } else {
            format!("repo {}: resuming {}", worktree.repo, plan.branch)
        });
        let output = match progress.run(
            runner,
            &switch,
            format!(
                "repo {}: {} worktree at {}",
                worktree.repo,
                if create { "creating" } else { "resuming" },
                worktree.path.display()
            ),
        ) {
            Ok(output) => output,
            Err(err) => return Err(spawn_failure(&switch, &err, &materialized)),
        };
        if !output.success() {
            let reported = reported_path(&output.stdout);
            return Err(failure(
                &switch,
                &output,
                &materialized,
                reported.map(|path| (worktree, path)),
            ));
        }

        if backend == WorktreeBackend::Twig {
            if !worktree.path.is_dir() {
                return Err(detail_failure(
                    &switch,
                    &materialized,
                    None,
                    format!(
                        "twig reported success but {} does not exist\n\
                         hint: run the command by hand to see its output",
                        worktree.path.display()
                    ),
                ));
            }
        } else if let Some(actual) = reported_path(&output.stdout) {
            if !same_path(&actual, &worktree.path) {
                return Err(detail_failure(
                    &switch,
                    &materialized,
                    Some((worktree, actual.clone())),
                    format!(
                        "worktrunk put the worktree at {actual}, expected {}\n\
                         hint: the branch may already be checked out in another worktree; \
                         remove it or use a different thread",
                        worktree.path.display()
                    ),
                ));
            }
        }

        materialized.push(worktree);
        println!("{} -> {}", worktree.repo, worktree.path.display());
    }

    if let Some(seed) = plan.seed.as_deref() {
        seed_from(
            &plan,
            seed,
            &wt,
            &config,
            total - 1,
            total,
            dry_run,
            progress,
            runner,
        )?;
    }

    let cmd = Cmd::new(argv::up_argv(&devenv, &plan)).with_cwd(plan.project_dir.clone());
    progress.phase(total, total, "devenv");
    if dry_run {
        println!("{}", cmd.display());
        return Ok(());
    }

    progress.info(format!(
        "starting thread {} in {} (profile {})",
        plan.thread,
        plan.project_dir.display(),
        plan.devenv_dir.display()
    ));
    progress.command(&cmd);
    progress.info("handing the terminal to devenv; its output follows");
    progress.finish();
    std::io::stdout().flush()?;
    exe.exec(&exec::non_interactive(cmd))
}

/// Copy one repo's gitignored files from the seed thread into this thread.
///
/// The seed's branch is read from its worktree path rather than assumed to be
/// `stack/<seed>`, because a thread can be created with `--branch`. A missing
/// seed worktree, an unreadable listing, or a failed copy is a warning: the
/// thread still starts, just cold.
#[allow(clippy::too_many_arguments)]
fn seed_from(
    plan: &ThreadPlan,
    seed: &str,
    wt: &str,
    config: &Path,
    index: usize,
    total: usize,
    dry_run: bool,
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<()> {
    progress.phase(index, total, format!("seeding from thread \"{seed}\""));

    for worktree in &plan.worktrees {
        if !clone::is_git_checkout(&worktree.clone) {
            progress.warn(format!(
                "repo {}: no canonical clone, skipping the copy from thread {seed}",
                worktree.repo
            ));
            continue;
        }

        let list = Cmd::new(argv::list_argv(wt, &worktree.clone, false))
            .with_env("WORKTRUNK_CONFIG_PATH", config.display().to_string());
        let output = match progress.run(
            runner,
            &list,
            format!("repo {}: looking for thread {seed}", worktree.repo),
        ) {
            Ok(output) if output.success() => output,
            Ok(output) => {
                progress.warn(format!(
                    "repo {}: cannot list worktrees (exit {}); skipping the copy from thread {seed}",
                    worktree.repo, output.status
                ));
                continue;
            }
            Err(err) => {
                progress.warn(format!(
                    "repo {}: cannot list worktrees ({err:#}); skipping the copy from thread {seed}",
                    worktree.repo
                ));
                continue;
            }
        };

        let seed_path = match seed_worktree_path(worktree, seed) {
            Some(path) => path,
            None => {
                progress.warn(format!(
                    "repo {}: cannot derive the seed path from {}; skipping the copy",
                    worktree.repo,
                    worktree.path.display()
                ));
                continue;
            }
        };

        let from = match seed_branch(&output.stdout, &seed_path) {
            Ok(Some(branch)) => branch,
            Ok(None) => {
                progress.warn(format!(
                    "repo {}: thread {seed} has no worktree at {}; skipping the copy",
                    worktree.repo,
                    seed_path.display()
                ));
                continue;
            }
            Err(err) => {
                progress.warn(format!(
                    "repo {}: {err:#}; skipping the copy from thread {seed}",
                    worktree.repo
                ));
                continue;
            }
        };

        let copy = Cmd::new(argv::copy_ignored_argv(
            wt,
            &worktree.clone,
            &from,
            &plan.branch,
        ))
        .with_env("WORKTRUNK_CONFIG_PATH", config.display().to_string());
        if dry_run {
            println!("{}", exec::shell_join(&copy.argv));
            continue;
        }

        progress.info(format!(
            "repo {}: copying gitignored files from {} to {}",
            worktree.repo, from, plan.branch
        ));
        match progress.run(
            runner,
            &copy,
            format!("repo {}: copying gitignored files", worktree.repo),
        ) {
            Ok(output) if output.success() => {
                if let Some(summary) = first_line(&output.stdout) {
                    progress.info(format!("repo {}: {summary}", worktree.repo));
                }
            }
            Ok(output) => progress.warn(format!(
                "repo {}: copy-ignored exited {}; the thread starts without the shared files\n{}",
                worktree.repo,
                output.status,
                output.stderr_tail(10)
            )),
            Err(err) => progress.warn(format!(
                "repo {}: copy-ignored could not run: {err:#}",
                worktree.repo
            )),
        }
    }

    Ok(())
}

/// `<root>/threads/<seed>/<repo>`, derived from this thread's worktree path so
/// the plan needs no root of its own.
fn seed_worktree_path(worktree: &Worktree, seed: &str) -> Option<std::path::PathBuf> {
    let threads = worktree.path.parent()?.parent()?;
    Some(threads.join(seed).join(&worktree.repo))
}

fn first_line(text: &str) -> Option<&str> {
    text.lines().map(str::trim).find(|line| !line.is_empty())
}

/// The command that materializes one worktree, depending on the stack's
/// backend. Twig runs from the clone and creates an ordinary linked worktree;
/// worktrunk also owns branch creation and removal.
fn create_cmd(
    backend: WorktreeBackend,
    wt: &str,
    twig: &str,
    worktree: &Worktree,
    branch: &str,
    create: bool,
    config: &Path,
) -> Cmd {
    match backend {
        WorktreeBackend::Worktrunk => Cmd::new(argv::switch_argv(
            wt,
            worktree,
            branch,
            &worktree.base,
            create,
        ))
        .with_env("WORKTRUNK_CONFIG_PATH", config.display().to_string()),
        WorktreeBackend::Twig => Cmd::new(argv::twig_new_argv(twig, worktree, branch, create))
            .with_cwd(worktree.clone.clone()),
    }
}

/// Fail before the first worktree when the profile has no devenv project.
fn require_profile(plan: &ThreadPlan) -> Result<()> {
    if !plan.devenv_dir.is_dir() {
        return Err(ConfigError::ProfileIncomplete {
            dir: plan.devenv_dir.clone(),
            detail: "directory is missing".to_string(),
        }
        .into());
    }
    if !plan.devenv_dir.join("devenv.nix").is_file() {
        return Err(ConfigError::ProfileIncomplete {
            dir: plan.devenv_dir.clone(),
            detail: "has no devenv.nix".to_string(),
        }
        .into());
    }
    Ok(())
}

/// Create the per-thread devenv project and record which profile it belongs to.
///
/// The profile marker lets `pot clean` check whether the thread's process
/// manager is still running without asking for the profile again.
fn prepare_project(plan: &ThreadPlan, profile: &str) -> Result<()> {
    fs::create_dir_all(&plan.project_dir)
        .with_context(|| format!("cannot create {}", plan.project_dir.display()))?;
    fs::write(plan.project_dir.join("profile"), format!("{profile}\n")).with_context(|| {
        format!(
            "cannot write the profile marker in {}",
            plan.project_dir.display()
        )
    })
}

/// Compare a path reported by worktrunk with the path pot planned.
fn same_path(actual: &str, expected: &Path) -> bool {
    let actual = Path::new(actual);
    match (fs::canonicalize(actual), fs::canonicalize(expected)) {
        (Ok(actual), Ok(expected)) => actual == expected,
        _ => actual == expected,
    }
}

/// A subprocess that ran and failed: the command, what already exists, and the
/// stderr tail.
fn failure(
    cmd: &Cmd,
    output: &Output,
    materialized: &[&Worktree],
    reported: Option<(&Worktree, String)>,
) -> anyhow::Error {
    let tail = output.stderr_tail(20);
    let tail = if tail.trim().is_empty() {
        "<no stderr>".to_string()
    } else {
        tail
    };
    detail_failure(
        cmd,
        materialized,
        reported,
        format!("exited {}\nstderr:\n{}", output.status, tail),
    )
}

/// A subprocess that could not be started at all.
fn spawn_failure(cmd: &Cmd, err: &anyhow::Error, materialized: &[&Worktree]) -> anyhow::Error {
    detail_failure(cmd, materialized, None, format!("could not run: {err:#}"))
}

/// The failure report: the command, the reason, and which repos exist.
fn detail_failure(
    cmd: &Cmd,
    materialized: &[&Worktree],
    reported: Option<(&Worktree, String)>,
    detail: String,
) -> anyhow::Error {
    let mut report = String::new();
    for worktree in materialized {
        report.push_str(&format!(
            "materialized {} -> {}\n",
            worktree.repo,
            worktree.path.display()
        ));
    }
    if let Some((worktree, path)) = reported {
        report.push_str(&format!("materialized {} -> {path}\n", worktree.repo));
    }
    if report.is_empty() {
        report.push_str("materialized: none\n");
    }

    anyhow::anyhow!("`{}` {}\n{}", cmd.display(), detail, report)
}

/// The `items[].branch` names in a `wt list --format=json` payload.
#[derive(Debug, Deserialize)]
struct BranchList {
    #[serde(default)]
    items: Vec<BranchItem>,
}

#[derive(Debug, Deserialize)]
struct BranchItem {
    branch: Option<String>,
    /// Schema 1 puts the path here; schema 2 nests it under `worktree`.
    path: Option<String>,
    worktree: Option<WorktreePath>,
}

impl BranchItem {
    fn worktree_path(&self) -> Option<&str> {
        self.path
            .as_deref()
            .or_else(|| self.worktree.as_ref().map(|w| w.path.as_str()))
    }
}

/// The branch checked out at `path`, if `wt list` reports that worktree.
fn seed_branch(stdout: &str, path: &Path) -> Result<Option<String>> {
    let list: BranchList = serde_json::from_str(stdout).context("cannot parse `wt list` output")?;
    for item in list.items {
        let Some(reported) = item.worktree_path() else {
            continue;
        };
        if same_path(reported, path) {
            return Ok(item.branch);
        }
    }
    Ok(None)
}

/// A `wt switch --format=json` payload. Current worktrunk prints `path` at the
/// top level; older payloads nested it under `worktree`.
#[derive(Debug, Deserialize)]
struct SwitchReport {
    path: Option<String>,
    worktree: Option<WorktreePath>,
}

#[derive(Debug, Deserialize)]
struct WorktreePath {
    path: String,
}

/// True when `wt list` reports the branch.
fn branch_exists(stdout: &str, branch: &str) -> Result<bool> {
    let list: BranchList = serde_json::from_str(stdout).context("cannot parse `wt list` output")?;
    Ok(list
        .items
        .iter()
        .any(|item| item.branch.as_deref() == Some(branch)))
}

/// The worktree path worktrunk reports for a switch, even on a nonzero exit.
fn reported_path(stdout: &str) -> Option<String> {
    let report: SwitchReport = serde_json::from_str(stdout).ok()?;
    report
        .path
        .or_else(|| report.worktree.map(|worktree| worktree.path))
}
