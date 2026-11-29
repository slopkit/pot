//! A thread's state, derived from the directories on disk and git.
//!
//! There is no worktree state file: a thread is the directories under
//! `threads/`, and each repo's branch, dirtiness and divergence come from
//! the canonical clone's worktree list and the worktree itself. The profile marker under `.pot` is only there to find the
//! profile for a running per-thread devenv project. `status` prints these
//! rows; `clean` decides from them.

use std::fs;
use std::path::Component;

use anyhow::{bail, Context, Result};
use serde::Serialize;

use crate::clone;
use crate::config::{is_plain_name, ConfigError, Manifest};
use crate::exec::{self, Cmd, Runner};
use crate::git;
use crate::progress::Progress;

/// One repo's state inside a thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Row {
    pub thread: String,
    pub repo: String,
    pub branch: String,
    pub path: String,
    pub modified: bool,
    pub untracked: bool,
    pub ahead: i64,
    pub behind: i64,
    pub dirty: bool,
}

/// The thread the working directory belongs to, if any.
///
/// A directory under `<root>/threads/<thread>/...` or
/// `<root>/.pot/threads/<thread>/...` selects that thread. This lets
/// `pot status` and `pot down` act on the thread the user is standing in
/// without an argument.
pub fn current(m: &Manifest) -> Option<String> {
    let cwd = fs::canonicalize(std::env::current_dir().ok()?).ok()?;
    for base in [m.root.join("threads"), m.root.join(".pot/threads")] {
        let Ok(rest) = cwd.strip_prefix(base) else {
            continue;
        };
        let Some(Component::Normal(name)) = rest.components().next() else {
            continue;
        };
        let name = name.to_string_lossy().into_owned();
        if is_plain_name(&name) {
            return Some(name);
        }
    }
    None
}

/// The requested thread, or every directory under `threads/`, sorted.
pub fn names(m: &Manifest, thread: Option<&str>) -> Result<Vec<String>> {
    match thread {
        Some(name) => {
            if !is_plain_name(name) {
                return Err(ConfigError::InvalidThread {
                    name: name.to_string(),
                }
                .into());
            }
            let dir = m.root.join("threads").join(name);
            if !dir.is_dir() {
                return Err(ConfigError::UnknownThread {
                    name: name.to_string(),
                }
                .into());
            }
            Ok(vec![name.to_string()])
        }
        None => {
            let mut names = Vec::new();
            let dir = m.root.join("threads");
            if dir.is_dir() {
                for entry in fs::read_dir(&dir)? {
                    let entry = entry?;
                    if entry.file_type()?.is_dir() {
                        names.push(entry.file_name().to_string_lossy().into_owned());
                    }
                }
            }
            names.sort();
            Ok(names)
        }
    }
}

/// One row per manifest repo that has a directory in the thread.
///
/// A directory that the repo's canonical clone does not list as a worktree
/// gets no row; `clean` reports it as a stray. Ahead and behind are measured
/// against the repo's ref in the canonical clone (see the glossary).
pub fn rows(
    m: &Manifest,
    thread: &str,
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<Vec<Row>> {
    let git_bin = exec::git_bin();
    let thread_dir = m.root.join("threads").join(thread);
    let mut rows = Vec::new();

    for (repo, entry) in &m.repos {
        let path = thread_dir.join(repo);
        if !path.is_dir() {
            continue;
        }
        let path = fs::canonicalize(&path).unwrap_or(path);

        if !clone::is_git_checkout(&entry.clone) {
            bail!(
                "repo '{repo}' has no canonical clone at {}\nhint: run `pot clone <profile>` (or `pot up <profile>`) to create it",
                entry.clone.display()
            );
        }

        let context = || format!("repo '{repo}' in thread '{thread}'");
        let list = Cmd::new(git::worktree_list_argv(&git_bin, &entry.clone));
        let output = progress.run(
            runner,
            &list,
            format!("repo {repo}: reading worktree state"),
        )?;
        if !output.success() {
            bail!(
                "`{}` for {} exited {}\n{}",
                list.display(),
                context(),
                output.status,
                output.stderr_tail(20)
            );
        }
        let worktrees = git::parse_worktree_list(&output.stdout);
        let Some(worktree) = git::worktree_at(&worktrees, &path) else {
            continue;
        };

        let changes = git::changes(runner, &git_bin, &path).with_context(context)?;
        let (ahead, behind) = match worktree.head.as_deref() {
            Some(head) => {
                let base = git::resolve_base(runner, &git_bin, &entry.clone, &entry.base_ref)
                    .with_context(context)?;
                (
                    git::ahead(runner, &git_bin, &entry.clone, &base, head)
                        .with_context(context)?,
                    git::behind(runner, &git_bin, &entry.clone, &base, head)
                        .with_context(context)?,
                )
            }
            None => (0, 0),
        };
        rows.push(Row {
            thread: thread.to_string(),
            repo: repo.clone(),
            branch: worktree.branch.clone().unwrap_or_else(|| "-".to_string()),
            path: path.display().to_string(),
            modified: changes.modified,
            untracked: changes.untracked,
            ahead,
            behind,
            dirty: changes.dirty(),
        });
    }

    Ok(rows)
}

/// Refuse to work on a thread whose per-thread devenv process manager is still
/// running. `devenv processes list` exits 0 only while a manager answers.
///
/// The check is read-only and shared by `clean` and `pull`, so the two cannot
/// drift on the skip rules: a thread with no profile marker, a marker naming a
/// profile the manifest no longer declares, and a host without devenv all pass.
/// `action` names the command in the hint: "before cleaning", "before pulling".
pub fn ensure_not_running(
    m: &Manifest,
    thread: &str,
    action: &str,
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
                 before {action}"
            );
        }
    }
    Ok(())
}
