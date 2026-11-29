//! `pot clean`: remove a thread's worktrees and branches, then its directory.
//!
//! The thread's state is derived exactly as `status` derives it, so a thread
//! that cannot be inspected cannot be removed either.

use std::fs;

use anyhow::{bail, Context, Result};

use crate::clone;
use crate::config::{is_plain_name, ConfigError, Manifest};
use crate::exec::{self, Cmd, Runner};
use crate::git;
use crate::progress::Progress;
use crate::thread;

/// Remove every worktree of the thread, then `threads/<thread>`.
///
/// Dirty worktrees are refused unless `force` is set: nothing is removed and
/// the message names every dirty repo. Directories that are not a registered
/// worktree are refused too, because pot cannot check them for local changes.
/// A registered worktree whose directory is already gone is pruned; its branch
/// is kept, because pot cannot inspect it. With `dry_run`, print the commands
/// and the directory that would be deleted, and change nothing.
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
    exec::require_git()?;
    thread::ensure_not_running(m, thread, "cleaning", progress, runner)?;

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

    // A clean worktree can still hold commits that are not on the repo's ref.
    // `branch -D` would delete them, so refuse until the caller says --force.
    // A branch whose work is already merged (a squash merge) is Ahead 0.
    let unmerged: Vec<&str> = rows
        .iter()
        .filter(|row| row.ahead > 0)
        .map(|row| row.repo.as_str())
        .collect();
    if !unmerged.is_empty() && !force {
        bail!(
            "thread '{thread}' has commits not on the repo's ref: {}; nothing removed (use --force)",
            unmerged.join(", ")
        );
    }

    let strays = stray_directories(&thread_dir, &rows)?;
    if !strays.is_empty() && !force {
        bail!(
            "thread '{thread}' has directories that are not worktrees of their repo: {}; nothing removed (use --force)",
            strays.join(", ")
        );
    }

    let git_bin = exec::git_bin();
    let mut commands: Vec<(&str, String, Cmd)> = Vec::new();
    for row in &rows {
        let Some(repo) = m.repos.get(&row.repo) else {
            continue;
        };
        let path = std::path::Path::new(&row.path);
        commands.push((
            row.repo.as_str(),
            format!("removing worktree {}", row.path),
            Cmd::new(git::worktree_remove_argv(&git_bin, &repo.clone, path)),
        ));
        // A detached worktree has no branch to delete.
        if row.branch != "-" {
            commands.push((
                row.repo.as_str(),
                format!("deleting branch {}", row.branch),
                Cmd::new(git::branch_delete_argv(&git_bin, &repo.clone, &row.branch)),
            ));
        }
    }
    for (name, repo) in &m.repos {
        let path = thread_dir.join(name);
        if path.exists() || !clone::is_git_checkout(&repo.clone) {
            continue;
        }
        let entries = git::worktrees(runner, &git_bin, &repo.clone)
            .with_context(|| format!("cannot list the worktrees of repo '{name}'"))?;
        if entries.iter().any(|entry| entry.path == path) {
            commands.push((
                name.as_str(),
                format!("pruning the missing worktree {}", path.display()),
                Cmd::new(git::worktree_prune_argv(&git_bin, &repo.clone)),
            ));
        }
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
    for (repo, action, cmd) in &commands {
        let output = match progress.run(runner, cmd, format!("repo {repo}: {action}")) {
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
        if !removed.contains(repo) {
            removed.push(repo);
        }
    }

    fs::remove_dir_all(&thread_dir)
        .with_context(|| format!("cannot remove {}", thread_dir.display()))?;
    if project_dir.is_dir() {
        fs::remove_dir_all(&project_dir)
            .with_context(|| format!("cannot remove {}", project_dir.display()))?;
    }
    progress.info(format!(
        "thread {thread}: removed ({} repo(s))",
        removed.len()
    ));
    Ok(())
}

/// Subdirectories of the thread that no row covers: a repo dropped from the
/// manifest, or a directory its canonical clone does not list as a worktree.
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
