//! Pure planning: manifest + profile + thread become a `ThreadPlan`.
//!
//! No subprocesses, no filesystem access, no environment reads.

use std::path::PathBuf;

use anyhow::Result;

use crate::config::{is_plain_name, ConfigError, Manifest};

/// A thread materialized on disk: one worktree per repo of the profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadPlan {
    pub thread: String,
    pub branch: String,
    /// The profile directory that holds `devenv.nix` and `devenv.yaml`.
    pub devenv_dir: PathBuf,
    /// The per-thread devenv project. It holds the process manager state,
    /// `.devenv`, and a `profile` marker, so two threads of one profile do not
    /// share ports or processes.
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

/// Resolve a profile into the thread it should materialize.
///
/// Defaults: thread = profile name, branch = `stack/<thread>`, worktree path =
/// `<root>/threads/<thread>/<repo>`. Repo order follows the profile.
pub fn thread_plan(
    m: &Manifest,
    profile: &str,
    thread: Option<&str>,
    branch: Option<&str>,
    base: Option<&str>,
) -> Result<ThreadPlan> {
    let resolved = m.profile(profile)?;
    let thread = thread.unwrap_or(&resolved.name).to_string();
    if !is_plain_name(&thread) {
        return Err(ConfigError::InvalidThread { name: thread }.into());
    }
    let branch = branch
        .map(str::to_string)
        .unwrap_or_else(|| format!("stack/{thread}"));

    if resolved.copy_ignored_from.as_deref() == Some(thread.as_str()) {
        return Err(ConfigError::SeedIsSelf { thread }.into());
    }

    let worktrees = resolved
        .repos
        .iter()
        .map(|repo| Worktree {
            repo: repo.name.clone(),
            clone: repo.clone.clone(),
            path: m.root.join("threads").join(&thread).join(&repo.name),
            base: base.unwrap_or(&repo.base_ref).to_string(),
        })
        .collect();

    let project_dir = m.root.join(".pot/threads").join(&thread);
    Ok(ThreadPlan {
        thread,
        branch,
        devenv_dir: resolved.devenv_dir,
        project_dir,
        seed: resolved.copy_ignored_from,
        copy_exclude: resolved.copy_exclude,
        worktrees,
    })
}
