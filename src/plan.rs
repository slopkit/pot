//! Pure planning: manifest + profile + thread root become a `ThreadPlan`.
//!
//! No subprocesses, no filesystem access, no environment reads.

use std::path::PathBuf;

use anyhow::Result;

use crate::config::{is_plain_name, ConfigError, Manifest};
use crate::layout::Root;

/// A thread materialized on disk: one worktree per repo of the profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadPlan {
    pub thread: String,
    /// The checkout that holds the thread.
    pub root: PathBuf,
    /// True when the thread lives in the primary checkout, so its worktrees
    /// are the canonical clones themselves.
    pub primary: bool,
    pub branch: String,
    /// The profile directory that holds `devenv.nix` and `devenv.yaml`.
    pub devenv_dir: PathBuf,
    /// The thread's devenv project, `<root>/.pot`. It holds the process manager
    /// state, `.devenv`, and a `profile` marker, so two threads of one profile
    /// do not share ports or processes.
    pub project_dir: PathBuf,
    /// Thread whose worktrees seed this thread with gitignored files.
    pub seed: Option<String>,
    /// Patterns the seed copy leaves out (`copy_exclude`).
    pub copy_exclude: Vec<String>,
    pub worktrees: Vec<Worktree>,
}

/// One repo's worktree inside a thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worktree {
    pub repo: String,
    pub clone: PathBuf,
    pub path: PathBuf,
    /// The ref the thread branch is created from: the repo's `ref`, unless the
    /// caller overrides it.
    pub base: String,
}

/// Resolve a profile into the thread it should materialize in `root`.
///
/// `m` is the manifest the thread root carries. The worktree of each repo is
/// `<root>/<clone>`; in the primary checkout that is the canonical clone.
/// Repo order follows the profile.
pub fn thread_plan(
    m: &Manifest,
    profile: &str,
    root: &Root,
    branch: &str,
    base: Option<&str>,
) -> Result<ThreadPlan> {
    let resolved = m.profile(profile)?;
    let thread = root.name.clone();
    if !is_plain_name(&thread) {
        return Err(ConfigError::InvalidThread { name: thread }.into());
    }

    if resolved.copy_ignored_from.as_deref() == Some(thread.as_str()) {
        return Err(ConfigError::SeedIsSelf { thread }.into());
    }

    let worktrees = resolved
        .repos
        .iter()
        .map(|repo| Worktree {
            repo: repo.name.clone(),
            clone: repo.clone.clone(),
            path: root.path.join(&repo.clone_rel),
            base: base.unwrap_or(&repo.base_ref).to_string(),
        })
        .collect();

    Ok(ThreadPlan {
        thread,
        root: root.path.clone(),
        primary: root.primary,
        branch: branch.to_string(),
        devenv_dir: resolved.devenv_dir,
        project_dir: root.project_dir(),
        seed: resolved.copy_ignored_from,
        copy_exclude: resolved.copy_exclude,
        worktrees,
    })
}

/// The branch a thread uses when none of its repos has a worktree yet and no
/// `--branch` was given: the thread root's own branch, so a T3 or hand-made
/// checkout keeps one name across the stack, else `stack/<thread>` when the
/// root sits on the stack's default branch (always so in the primary
/// checkout, whose clones must leave their ref).
pub fn default_branch(root: &Root, default: &str) -> String {
    match &root.branch {
        Some(branch) if !root.primary && branch != default => branch.clone(),
        _ => format!("stack/{}", root.name),
    }
}
