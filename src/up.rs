//! `pot up`: materialize the thread, then hand the terminal to devenv.

use std::io::Write;

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::argv;
use crate::clone;
use crate::config::Manifest;
use crate::exec::{self, Cmd, Exec, Output, Runner};
use crate::plan::{self, Worktree};
use crate::progress::Progress;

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
                    &m.root,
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

        let create = match branch_exists(&output.stdout, &plan.branch) {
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
            &m.root,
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

        materialized.push(worktree);
        println!("{} -> {}", worktree.repo, worktree.path.display());
    }

    let cmd = Cmd::new(argv::up_argv(&devenv, &plan)).with_cwd(plan.devenv_dir.clone());
    progress.phase(total, total, "devenv");
    if dry_run {
        println!("{}", cmd.display());
        return Ok(());
    }

    progress.info(format!(
        "starting the stack in {}",
        plan.devenv_dir.display()
    ));
    progress.command(&cmd);
    progress.info("handing the terminal to devenv; its output follows");
    progress.finish();
    std::io::stdout().flush()?;
    exe.exec(&exec::non_interactive(cmd))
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

/// The `worktree.path` in a `wt switch --format=json` payload.
#[derive(Debug, Deserialize)]
struct SwitchReport {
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
    report.worktree.map(|worktree| worktree.path)
}
