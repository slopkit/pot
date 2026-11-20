//! A thread's state, derived from the directories on disk and
//! `wt list --format=json`.
//!
//! There is no worktree state file: a thread is the directories under
//! `threads/`, and each repo's branch, dirtiness and divergence come from
//! worktrunk. The profile marker under `.pot` is only there to find the
//! profile for a running per-thread devenv project. `status` prints these
//! rows; `clean` decides from them.

use std::fs;
use std::path::{Component, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::argv;
use crate::clone;
use crate::config::{is_plain_name, ConfigError, Manifest};
use crate::exec::{self, Cmd, Runner};
use crate::progress::Progress;
use crate::wt;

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
pub fn rows(
    m: &Manifest,
    thread: &str,
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<Vec<Row>> {
    let wt = exec::wt_bin();
    let config = m.root.join(".pot/worktrunk.toml");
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

        let cmd = Cmd::new(argv::list_argv(&wt, &entry.clone, false))
            .with_env("WORKTRUNK_CONFIG_PATH", config.display().to_string());
        let output = progress.run(runner, &cmd, format!("repo {repo}: reading worktree state"))?;
        if !output.success() {
            bail!(
                "`{}` for repo '{repo}' in thread '{thread}' exited {}\n{}",
                cmd.display(),
                output.status,
                output.stderr_tail(20)
            );
        }

        wt::require_list_schema(
            &output.stdout,
            &format!("repo '{repo}' in thread '{thread}'"),
        )?;

        let list: List = serde_json::from_str(&output.stdout).with_context(|| {
            format!("cannot parse `wt list` output for repo '{repo}' in thread '{thread}'")
        })?;

        let Some(item) = list.items.into_iter().find(|item| {
            item.worktree_path()
                .map(|reported| fs::canonicalize(&reported).unwrap_or(reported) == path)
                .unwrap_or(false)
        }) else {
            continue;
        };

        let changes = item.changes();
        let dirty = changes.staged
            || changes.modified
            || changes.untracked
            || changes.renamed
            || changes.deleted
            || changes.conflicted.unwrap_or(false);
        let branch = item.branch.clone().unwrap_or_else(|| "-".to_string());
        let (ahead, behind) = (item.ahead(), item.behind());
        rows.push(Row {
            thread: thread.to_string(),
            repo: repo.clone(),
            branch,
            path: path.display().to_string(),
            modified: changes.modified,
            untracked: changes.untracked,
            ahead,
            behind,
            dirty,
        });
    }

    Ok(rows)
}

#[derive(Debug, Deserialize)]
struct List {
    items: Vec<Item>,
}

#[derive(Debug, Deserialize)]
struct Item {
    branch: Option<String>,
    worktree: Option<Worktree>,
    default_branch: Option<DefaultBranch>,
}

#[derive(Debug, Deserialize)]
struct Worktree {
    path: String,
    changes: Option<Changes>,
}

#[derive(Debug, Default, Deserialize, Clone)]
struct Changes {
    #[serde(default)]
    staged: bool,
    #[serde(default)]
    modified: bool,
    #[serde(default)]
    untracked: bool,
    #[serde(default)]
    renamed: bool,
    #[serde(default)]
    deleted: bool,
    #[serde(default)]
    conflicted: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct DefaultBranch {
    ahead: Option<i64>,
    behind: Option<i64>,
}

impl Item {
    fn worktree_path(&self) -> Option<PathBuf> {
        self.worktree
            .as_ref()
            .map(|worktree| PathBuf::from(&worktree.path))
    }

    fn changes(&self) -> Changes {
        self.worktree
            .as_ref()
            .and_then(|worktree| worktree.changes.as_ref())
            .cloned()
            .unwrap_or_default()
    }

    fn ahead(&self) -> i64 {
        self.default_branch
            .as_ref()
            .and_then(|branch| branch.ahead)
            .unwrap_or(0)
    }

    fn behind(&self) -> i64 {
        self.default_branch
            .as_ref()
            .and_then(|branch| branch.behind)
            .unwrap_or(0)
    }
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
