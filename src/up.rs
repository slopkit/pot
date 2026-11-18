//! `pot up`: materialize the thread, then hand the terminal to devenv.

use std::fs;
use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::argv;
use crate::clone;
use crate::config::{ConfigError, Manifest};
use crate::exec::{self, Cmd, Exec, Output, Runner};
use crate::plan::{self, ThreadPlan, Worktree};
use crate::progress::Progress;
use crate::wt;

/// Materialize every worktree of the thread, then exec `devenv … up`.
///
/// A dry run still asks worktrunk which branches exist, so the printed switch
/// line is the one the real run would use; it spawns nothing else. Missing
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
    let devenv = exec::devenv_bin();
    let config = m.root.join(".pot/worktrunk.toml");
    let mut materialized: Vec<&Worktree> = Vec::new();

    exec::require_wt()?;
    if !dry_run {
        exec::require_devenv()?;
        require_profile(&plan)?;
        prepare_project(&plan, profile)?;
    }

    // One phase for the thread itself, one per repo, one to hand off to devenv.
    let total = plan.worktrees.len() + 2;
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
                let switch = Cmd::new(argv::switch_argv(
                    &wt,
                    worktree,
                    &plan.branch,
                    &worktree.base,
                    true,
                ))
                .with_env("WORKTRUNK_CONFIG_PATH", config.display().to_string());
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
        let switch = Cmd::new(argv::switch_argv(
            &wt,
            worktree,
            &plan.branch,
            &worktree.base,
            create,
        ))
        .with_env("WORKTRUNK_CONFIG_PATH", config.display().to_string());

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

        if let Some(actual) = reported_path(&output.stdout) {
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
