//! `pot clean`: remove a thread's worktrees and branches, then its directory.
//!
//! The thread's state is derived exactly as `status` derives it, so a thread
//! that cannot be inspected cannot be removed either.

use std::fs;

use anyhow::{bail, Context, Result};

use crate::argv;
use crate::config::{ConfigError, Manifest};
use crate::exec::{self, Cmd, Runner};
use crate::thread;

/// Remove every worktree of the thread, then `threads/<thread>`.
///
/// Dirty worktrees are refused unless `force` is set: nothing is removed and
/// the message names every dirty repo. With `dry_run`, print the remove
/// commands and the directory that would be deleted, and change nothing.
pub fn clean(
    m: &Manifest,
    thread: &str,
    dry_run: bool,
    force: bool,
    runner: &dyn Runner,
) -> Result<()> {
    if !thread::is_plain_name(thread) {
        return Err(ConfigError::UnknownThread {
            name: thread.to_string(),
        }
        .into());
    }
    thread::names(m, Some(thread))?;

    let thread_dir = m.root.join("threads").join(thread);
    let rows = thread::rows(m, thread, runner)?;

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

    let wt = exec::wt_bin();
    let config = m.root.join(".pot/worktrunk.toml");
    let mut commands = Vec::with_capacity(rows.len());
    for row in &rows {
        let Some(repo) = m.repos.get(&row.repo) else {
            continue;
        };
        commands.push(
            Cmd::new(argv::remove_argv_for(&wt, &repo.clone, &row.branch))
                .with_env("WORKTRUNK_CONFIG_PATH", config.display().to_string()),
        );
    }

    if dry_run {
        for cmd in &commands {
            println!("{}", cmd.display());
        }
        println!(
            "rm -rf {}",
            exec::shell_quote(&thread_dir.display().to_string())
        );
        return Ok(());
    }

    for cmd in &commands {
        let output = runner.run(cmd)?;
        if !output.success() {
            let tail = output.stderr_tail(20);
            let tail = if tail.trim().is_empty() {
                "<no stderr>".to_string()
            } else {
                tail
            };
            bail!(
                "`{}` exited {}\nstderr:\n{}",
                cmd.display(),
                output.status,
                tail
            );
        }
    }

    fs::remove_dir_all(&thread_dir)
        .with_context(|| format!("cannot remove {}", thread_dir.display()))?;
    Ok(())
}
