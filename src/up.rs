//! `pot up`: materialize the thread, then hand the terminal to devenv.

use std::fs;
use std::io::Write;

use anyhow::{Context, Result};

use crate::argv;
use crate::clone;
use crate::config::{ConfigError, Manifest, WorktreeBackend};
use crate::exec::{self, Cmd, Exec, Output, Runner};
use crate::git;
use crate::plan::{self, ThreadPlan, Worktree};
use crate::progress::Progress;
use crate::seed;

/// Materialize every worktree of the thread, then exec `devenv … up`.
///
/// For each repo, pot reads the canonical clone's worktree list: a worktree
/// already at the planned path is resumed without a call, a branch checked out
/// elsewhere stops the run, and otherwise the worktree is created, with a new
/// branch from the base or on the existing branch. A dry run runs only those
/// read-only git calls and prints the commands that would create worktrees.
/// Missing canonical clones are reported (and created on a real run) first.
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
    let git_bin = exec::git_bin();
    let twig = if m.stack.worktree_backend == WorktreeBackend::Twig {
        exec::twig_cmd()?
    } else {
        Vec::new()
    };
    let backend = m.stack.worktree_backend;
    let devenv = exec::devenv_bin();
    let mut materialized: Vec<&Worktree> = Vec::new();

    exec::require_git()?;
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
                // so print the create form without asking git.
                let create = create_cmd(
                    backend,
                    &git_bin,
                    &twig,
                    worktree,
                    &plan.branch,
                    &worktree.base,
                    true,
                );
                println!("{}", exec::shell_join(&create.argv));
                continue;
            }
        }

        let list = Cmd::new(git::worktree_list_argv(&git_bin, &worktree.clone));
        let output = match progress.run(
            runner,
            &list,
            format!("repo {}: reading its worktrees", worktree.repo),
        ) {
            Ok(output) => output,
            Err(err) => return Err(spawn_failure(&list, &err, &materialized)),
        };
        if !output.success() {
            return Err(failure(&list, &output, &materialized));
        }
        let entries = git::parse_worktree_list(&output.stdout);

        if let Some(existing) = git::worktree_at(&entries, &worktree.path) {
            if existing.branch.as_deref() != Some(plan.branch.as_str()) {
                return Err(detail_failure(
                    &list,
                    &materialized,
                    format!(
                        "{} is already a worktree on {}, not {}\n\
                         hint: pass the thread's branch with --branch, or remove the worktree",
                        worktree.path.display(),
                        existing.branch.as_deref().unwrap_or("a detached HEAD"),
                        plan.branch
                    ),
                ));
            }
            if !dry_run {
                progress.info(format!("repo {}: resuming {}", worktree.repo, plan.branch));
                materialized.push(worktree);
                println!("{} -> {}", worktree.repo, worktree.path.display());
            }
            continue;
        }
        if let Some(other) = entries
            .iter()
            .find(|entry| entry.branch.as_deref() == Some(plan.branch.as_str()))
        {
            return Err(detail_failure(
                &list,
                &materialized,
                format!(
                    "branch {} is already checked out at {}\n\
                     hint: remove that worktree, or use a different thread or --branch",
                    plan.branch,
                    other.path.display()
                ),
            ));
        }

        let exists = Cmd::new(git::branch_exists_argv(
            &git_bin,
            &worktree.clone,
            &plan.branch,
        ));
        let create = match git::branch_exists(runner, &git_bin, &worktree.clone, &plan.branch) {
            Ok(exists) => !exists,
            Err(err) => return Err(spawn_failure(&exists, &err, &materialized)),
        };
        let base = if create {
            match git::resolve_base(runner, &git_bin, &worktree.clone, &worktree.base) {
                Ok(base) => base,
                Err(err) => return Err(spawn_failure(&exists, &err, &materialized)),
            }
        } else {
            worktree.base.clone()
        };
        let cmd = create_cmd(
            backend,
            &git_bin,
            &twig,
            worktree,
            &plan.branch,
            &base,
            create,
        );

        if dry_run {
            println!("{}", exec::shell_join(&cmd.argv));
            continue;
        }

        progress.info(if create {
            format!(
                "repo {}: creating {} from {}",
                worktree.repo, plan.branch, worktree.base
            )
        } else {
            format!("repo {}: checking out {}", worktree.repo, plan.branch)
        });
        if let Some(parent) = worktree.path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("cannot create {}", parent.display()))?;
        }
        let output = match progress.run(
            runner,
            &cmd,
            format!(
                "repo {}: creating worktree at {}",
                worktree.repo,
                worktree.path.display()
            ),
        ) {
            Ok(output) => output,
            Err(err) => return Err(spawn_failure(&cmd, &err, &materialized)),
        };
        if !output.success() {
            return Err(failure(&cmd, &output, &materialized));
        }
        if !worktree.path.is_dir() {
            return Err(detail_failure(
                &cmd,
                &materialized,
                format!(
                    "the command reported success but {} does not exist\n\
                     hint: run the command by hand to see its output",
                    worktree.path.display()
                ),
            ));
        }

        materialized.push(worktree);
        println!("{} -> {}", worktree.repo, worktree.path.display());
    }

    if let Some(seed) = plan.seed.as_deref() {
        seed_from(
            &plan,
            seed,
            &git_bin,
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
/// The source is `threads/<seed>/<repo>`, used only when the repo's canonical
/// clone registers it as a worktree. A missing or foreign seed folder, an
/// unreadable listing, or a failed copy is a warning: the thread still starts,
/// just cold.
#[allow(clippy::too_many_arguments)]
fn seed_from(
    plan: &ThreadPlan,
    seed: &str,
    git_bin: &str,
    index: usize,
    total: usize,
    dry_run: bool,
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<()> {
    progress.phase(index, total, format!("seeding from thread \"{seed}\""));

    for worktree in &plan.worktrees {
        let skip = |why: String| {
            progress.warn(format!(
                "repo {}: {why}; the thread starts without the seed's files",
                worktree.repo
            ))
        };
        if !clone::is_git_checkout(&worktree.clone) {
            skip(format!("no canonical clone to check thread {seed} against"));
            continue;
        }
        let Some(source) = seed_worktree_path(worktree, seed) else {
            skip(format!(
                "cannot derive the seed path from {}",
                worktree.path.display()
            ));
            continue;
        };
        if !source.is_dir() {
            skip(format!(
                "thread {seed} has no worktree at {}",
                source.display()
            ));
            continue;
        }

        let list = Cmd::new(git::worktree_list_argv(git_bin, &worktree.clone));
        let entries = match progress.run(
            runner,
            &list,
            format!("repo {}: looking for thread {seed}", worktree.repo),
        ) {
            Ok(output) if output.success() => git::parse_worktree_list(&output.stdout),
            Ok(output) => {
                skip(format!("cannot list worktrees (exit {})", output.status));
                continue;
            }
            Err(err) => {
                skip(format!("cannot list worktrees ({err:#})"));
                continue;
            }
        };
        if git::worktree_at(&entries, &source).is_none() {
            skip(format!(
                "{} is not a worktree of {}",
                source.display(),
                worktree.clone.display()
            ));
            continue;
        }

        if dry_run {
            println!(
                "# copy ignored files from {} to {}",
                exec::shell_quote(&source.display().to_string()),
                exec::shell_quote(&worktree.path.display().to_string())
            );
            continue;
        }

        let ignored = Cmd::new(git::ignored_argv(git_bin, &source));
        let candidates = match progress.run(
            runner,
            &ignored,
            format!(
                "repo {}: listing ignored files in thread {seed}",
                worktree.repo
            ),
        ) {
            Ok(output) if output.success() => git::parse_ignored(&output.stdout),
            Ok(output) => {
                skip(format!(
                    "`{}` exited {}\n{}",
                    ignored.display(),
                    output.status,
                    output.stderr_tail(10)
                ));
                continue;
            }
            Err(err) => {
                skip(format!("cannot list ignored files ({err:#})"));
                continue;
            }
        };

        let paths: Vec<std::path::PathBuf> = entries.iter().map(|e| e.path.clone()).collect();
        let filter = match seed::Filter::new(&source, &paths, &plan.copy_exclude) {
            Ok(filter) => filter,
            Err(err) => {
                skip(format!("{err:#}"));
                continue;
            }
        };
        progress.info(format!(
            "repo {}: copying ignored files from {}",
            worktree.repo,
            source.display()
        ));
        match seed::copy(&source, &worktree.path, &candidates, &filter) {
            Ok(report) => {
                progress.info(format!("repo {}: {}", worktree.repo, report.summary()));
                for error in &report.errors {
                    progress.warn(format!("repo {}: not copied: {error}", worktree.repo));
                }
            }
            Err(err) => skip(format!("{err:#}")),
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

/// The command that materializes one worktree, depending on the stack's
/// backend. Both produce an ordinary linked worktree of the canonical clone.
fn create_cmd(
    backend: WorktreeBackend,
    git_bin: &str,
    twig: &[String],
    worktree: &Worktree,
    branch: &str,
    base: &str,
    create: bool,
) -> Cmd {
    match backend {
        WorktreeBackend::Git => Cmd::new(git::worktree_add_argv(
            git_bin,
            &worktree.clone,
            &worktree.path,
            branch,
            base,
            create,
        )),
        WorktreeBackend::Twig => {
            Cmd::new(argv::twig_new_argv(twig, worktree, branch, base, create))
                .with_cwd(worktree.clone.clone())
        }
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

/// A subprocess that ran and failed: the command, what already exists, and the
/// stderr tail.
fn failure(cmd: &Cmd, output: &Output, materialized: &[&Worktree]) -> anyhow::Error {
    let tail = output.stderr_tail(20);
    let tail = if tail.trim().is_empty() {
        "<no stderr>".to_string()
    } else {
        tail
    };
    detail_failure(
        cmd,
        materialized,
        format!("exited {}\nstderr:\n{}", output.status, tail),
    )
}

/// A subprocess that could not be started at all.
fn spawn_failure(cmd: &Cmd, err: &anyhow::Error, materialized: &[&Worktree]) -> anyhow::Error {
    detail_failure(cmd, materialized, format!("could not run: {err:#}"))
}

/// The failure report: the command, the reason, and which repos exist.
fn detail_failure(cmd: &Cmd, materialized: &[&Worktree], detail: String) -> anyhow::Error {
    let mut report = String::new();
    for worktree in materialized {
        report.push_str(&format!(
            "materialized {} -> {}\n",
            worktree.repo,
            worktree.path.display()
        ));
    }
    if report.is_empty() {
        report.push_str("materialized: none\n");
    }

    anyhow::anyhow!("`{}` {}\n{}", cmd.display(), detail, report)
}
