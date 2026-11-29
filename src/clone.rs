//! Canonical clones: the `repos/<name>` checkouts that thread worktrees branch
//! from.
//!
//! `pot up` makes them when they are missing, because a stack manifest already
//! names every URL and a fresh checkout of the stack should not need a manual
//! `git clone` per repo first. `pot clone` exposes the same step on its own.

use std::fs;
use std::path::Path;

use anyhow::{bail, Result};

use crate::config::Manifest;
use crate::exec::{self, Cmd, Runner};
use crate::progress::Progress;

/// `git clone <url> <path>`
pub fn clone_argv(git: &str, url: &str, path: &Path) -> Vec<String> {
    vec![
        git.to_string(),
        "clone".to_string(),
        url.to_string(),
        path.display().to_string(),
    ]
}

/// True when `path` is a git checkout pot can create worktrees from.
pub fn is_git_checkout(path: &Path) -> bool {
    path.join(".git").exists()
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Summary {
    pub cloned: usize,
    pub reused: usize,
}

/// Ensure one repo's canonical clone exists. Returns whether it cloned.
pub fn ensure_repo(
    m: &Manifest,
    repo: &str,
    progress: &Progress,
    runner: &dyn Runner,
    dry_run: bool,
) -> Result<bool> {
    let entry = match m.repos.get(repo) {
        Some(entry) => entry,
        None => bail!("no [repos.{repo}] in {}", m.root.join("pot.toml").display()),
    };

    if is_git_checkout(&entry.clone) {
        return Ok(false);
    }
    if entry.clone.exists() {
        let empty = fs::read_dir(&entry.clone)
            .map(|mut entries| entries.next().is_none())
            .unwrap_or(false);
        if !empty {
            bail!(
                "{} exists but is not a git checkout; move it aside or fix `clone` for repo '{repo}'",
                entry.clone.display()
            );
        }
    }

    let command = Cmd::new(clone_argv(&exec::git_bin(), &entry.url, &entry.clone));
    if dry_run {
        println!("{}", command.display());
        return Ok(false);
    }

    exec::require_git()?;
    if let Some(parent) = entry.clone.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| anyhow::anyhow!("cannot create {}: {err}", parent.display()))?;
    }

    progress.info(format!(
        "repo {repo}: cloning {} into {}",
        entry.url,
        entry.clone.display()
    ));
    let output = progress.run(runner, &command, format!("repo {repo}: git clone"))?;
    if !output.success() {
        let tail = output.stderr_tail(20);
        let tail = if tail.trim().is_empty() {
            "<no stderr>".to_string()
        } else {
            tail
        };
        bail!(
            "`{}` exited {}\nstderr:\n{}\nhint: check the URL and access for repo '{repo}', then retry `pot clone <profile>`",
            command.display(),
            output.status,
            tail
        );
    }
    if !is_git_checkout(&entry.clone) {
        bail!(
            "`{}` exited 0 but {} is not a git checkout",
            command.display(),
            entry.clone.display()
        );
    }
    Ok(true)
}

/// Ensure every canonical clone a profile needs.
pub fn ensure_profile(
    m: &Manifest,
    profile: &str,
    progress: &Progress,
    runner: &dyn Runner,
    dry_run: bool,
) -> Result<Summary> {
    let resolved = m.profile(profile)?;
    let mut summary = Summary::default();
    for repo in &resolved.repos {
        if ensure_repo(m, &repo.name, progress, runner, dry_run)? {
            summary.cloned += 1;
        } else {
            summary.reused += 1;
        }
    }
    Ok(summary)
}
