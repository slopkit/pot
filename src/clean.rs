//! `pot clean`: remove a thread's worktrees and branches, then its directory.
//!
//! The thread's state is derived exactly as `status` derives it, so a thread
//! that cannot be inspected cannot be removed either.

use std::fs;

use anyhow::{bail, Context, Result};

use crate::argv;
use crate::config::{is_plain_name, ConfigError, Manifest};
use crate::exec::{self, Cmd, Runner};
use crate::progress::Progress;
use crate::thread;

/// Remove every worktree of the thread, then `threads/<thread>`.
///
/// Dirty worktrees are refused unless `force` is set: nothing is removed and
/// the message names every dirty repo. Directories with no matching worktrunk
/// row are refused too, because pot cannot check them for local changes. With
/// `dry_run`, print the remove commands and the directory that would be
/// deleted, and change nothing.
pub fn clean(
    m: &Manifest,
    thread: &str,
    dry_run: bool,
    force: bool,
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<()> {
    if !is_plain_name(thread) {
        return Err(ConfigError::UnknownThread {
            name: thread.to_string(),
        }
        .into());
    }
    thread::names(m, Some(thread))?;
    exec::require_wt()?;
    ensure_not_running(m, thread, progress, runner)?;

    let thread_dir = m.root.join("threads").join(thread);
    let project_dir = m.root.join(".pot/threads").join(thread);
    progress.info(format!("thread {thread}: checking worktree state"));
    let rows = thread::rows(m, thread, progress, runner)?;

    let dirty: Vec<&str> = rows
        .iter()
        .filter(|row| row.dirty)
        .map(|row| row.repo.as_str())
        .collect();
    if !dirty.is_empty() && !force {
        bail!(
            "thread '{thread}' has dirty worktrees: {}; nothing removed (use --force)",
            dirty.join(", ")
        );
    }

    // A clean worktree can still hold commits that are not on the default
    // branch. worktrunk's --force-delete would delete that branch, so refuse
    // until the caller says --force.
    let unmerged: Vec<&str> = rows
        .iter()
        .filter(|row| row.ahead > 0)
        .map(|row| row.repo.as_str())
        .collect();
    if !unmerged.is_empty() && !force {
        bail!(
            "thread '{thread}' has commits not on the default branch: {}; nothing removed (use --force)",
            unmerged.join(", ")
        );
    }

    let strays = stray_directories(&thread_dir, &rows)?;
    if !strays.is_empty() && !force {
        bail!(
            "thread '{thread}' has directories with no worktree row: {}; nothing removed (use --force)",
            strays.join(", ")
        );
    }

    let wt = exec::wt_bin();
    let config = m.root.join(".pot/worktrunk.toml");
    let mut commands = Vec::with_capacity(rows.len());
    for row in &rows {
        let Some(repo) = m.repos.get(&row.repo) else {
            continue;
        };
        // A detached worktree has no branch name; worktrunk also accepts the
        // worktree path.
        let target = if row.branch == "-" {
            row.path.clone()
        } else {
            row.branch.clone()
        };
        commands.push((
            row.repo.as_str(),
            row.branch.clone(),
            Cmd::new(argv::remove_argv_for(&wt, &repo.clone, &target))
                .with_env("WORKTRUNK_CONFIG_PATH", config.display().to_string()),
        ));
    }

    if dry_run {
        for (_, _, cmd) in &commands {
            println!("{}", cmd.display());
        }
        println!(
            "rm -rf {}",
            exec::shell_quote(&thread_dir.display().to_string())
        );
        if project_dir.is_dir() {
            println!(
                "rm -rf {}",
                exec::shell_quote(&project_dir.display().to_string())
            );
        }
        return Ok(());
    }

    let mut removed: Vec<&str> = Vec::with_capacity(commands.len());
    for (repo, branch, cmd) in &commands {
        progress.info(format!(
            "repo {repo}: removing worktree and branch {branch}"
        ));
        let output = match progress.run(runner, cmd, format!("repo {repo}: removing worktree")) {
            Ok(output) => output,
            Err(err) => bail!(
                "`{}` could not run: {err:#}\nremoved: {}",
                cmd.display(),
                summarize(&removed)
            ),
        };
        if !output.success() {
            let tail = output.stderr_tail(20);
            let tail = if tail.trim().is_empty() {
                "<no stderr>".to_string()
            } else {
                tail
            };
            bail!(
                "`{}` exited {}\nstderr:\n{}\nremoved: {}",
                cmd.display(),
                output.status,
                tail,
                summarize(&removed)
            );
        }
        removed.push(repo);
    }

    fs::remove_dir_all(&thread_dir)
        .with_context(|| format!("cannot remove {}", thread_dir.display()))?;
    if project_dir.is_dir() {
        fs::remove_dir_all(&project_dir)
            .with_context(|| format!("cannot remove {}", project_dir.display()))?;
    }
    progress.info(format!(
        "thread {thread}: removed ({} worktree(s))",
        removed.len()
    ));
    Ok(())
}

/// Refuse to delete a thread whose per-thread devenv process manager is still
/// running. `devenv processes list` exits 0 only while a manager answers.
fn ensure_not_running(
    m: &Manifest,
    thread: &str,
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<()> {
    let project_dir = m.root.join(".pot/threads").join(thread);
    let marker = project_dir.join("profile");
    let Ok(profile) = fs::read_to_string(&marker) else {
        return Ok(());
    };
    let profile = profile.trim();
    let Ok(resolved) = m.profile(profile) else {
        return Ok(());
    };
    if !exec::program_exists(&exec::devenv_bin()) {
        return Ok(());
    }

    progress.info(format!(
        "thread {thread}: checking whether the stack is running"
    ));
    let cmd = Cmd::new(vec![
        exec::devenv_bin(),
        "--from".to_string(),
        format!("path:{}", resolved.devenv_dir.display()),
        "processes".to_string(),
        "list".to_string(),
    ])
    .with_cwd(project_dir);
    if let Ok(output) = runner.run(&cmd) {
        if output.success() {
            bail!(
                "thread '{thread}' is still running; stop it with `pot down {profile} --thread {thread}` \
                 before cleaning"
            );
        }
    }
    Ok(())
}

/// Subdirectories of the thread that no worktrunk row covers: a repo dropped
/// from the manifest, or a worktree worktrunk no longer knows.
fn stray_directories(thread_dir: &std::path::Path, rows: &[thread::Row]) -> Result<Vec<String>> {
    let mut strays = Vec::new();
    for entry in
        fs::read_dir(thread_dir).with_context(|| format!("cannot read {}", thread_dir.display()))?
    {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if !rows.iter().any(|row| row.repo == name) {
            strays.push(name);
        }
    }
    strays.sort();
    Ok(strays)
}

fn summarize(repos: &[&str]) -> String {
    if repos.is_empty() {
        "none".to_string()
    } else {
        repos.join(", ")
    }
}
