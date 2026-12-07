//! Where the stack's checkouts are: the primary checkout and its thread roots.
//!
//! A thread root is a linked worktree of the stack repo and holds exactly one
//! thread. The primary checkout holds the canonical clones and may hold one
//! thread of its own. Discovery reads the stack repo's worktree registry from
//! disk (`$GIT_COMMON_DIR/worktrees/<id>/gitdir` and `HEAD`, as documented in
//! gitrepository-layout(5)), so it needs no subprocess and finds roots that
//! T3 or a plain `git worktree add` created as well as pot's own.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use crate::config::ConfigError;

/// One checkout of the stack: the primary checkout or a thread root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Root {
    /// The thread's name: the checkout's directory name.
    pub name: String,
    pub path: PathBuf,
    pub primary: bool,
    /// The stack repo branch checked out here, if any.
    pub branch: Option<String>,
}

impl Root {
    /// The thread's devenv project: `.devenv`, `devenv.lock`, the process
    /// manager state, and the `profile` marker.
    pub fn project_dir(&self) -> PathBuf {
        self.path.join(".pot")
    }

    /// The profile `pot up` last started here, if any.
    pub fn profile(&self) -> Option<String> {
        let text = fs::read_to_string(self.project_dir().join("profile")).ok()?;
        let text = text.trim();
        (!text.is_empty()).then(|| text.to_string())
    }

    /// A thread root always holds a thread. The primary checkout holds one
    /// once `pot up` has started it there.
    pub fn has_thread(&self) -> bool {
        !self.primary || self.project_dir().join("profile").is_file()
    }
}

/// Every checkout of the stack, as found from one of them.
#[derive(Debug, Clone)]
pub struct Layout {
    pub primary: PathBuf,
    /// The primary checkout first, then thread roots sorted by name.
    pub roots: Vec<Root>,
    /// The checkout pot runs in.
    pub here: PathBuf,
    /// False when the stack root is not a git repo: then the primary checkout
    /// is the only root.
    pub stack_repo: bool,
}

/// A thread left in the layout `pot migrate` replaces: `threads/<name>` and
/// `.pot/threads/<name>` inside one checkout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Legacy {
    pub root: PathBuf,
    pub name: String,
}

impl Legacy {
    pub fn dir(&self) -> PathBuf {
        self.root.join("threads").join(&self.name)
    }

    pub fn project_dir(&self) -> PathBuf {
        self.root.join(".pot/threads").join(&self.name)
    }
}

impl Layout {
    /// Find the stack's checkouts from `root`, the directory holding the
    /// `pot.toml` pot loaded.
    pub fn discover(root: &Path) -> Result<Layout> {
        let here = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        let dot_git = here.join(".git");
        if !dot_git.exists() {
            return Ok(Layout {
                primary: here.clone(),
                roots: vec![Root {
                    name: dir_name(&here),
                    path: here.clone(),
                    primary: true,
                    branch: None,
                }],
                here,
                stack_repo: false,
            });
        }

        let common = common_dir(&here, &dot_git)?;
        let primary = main_worktree(&common)?;
        let mut roots = vec![Root {
            name: dir_name(&primary),
            path: primary.clone(),
            primary: true,
            branch: head_branch(&common.join("HEAD")),
        }];

        let mut linked = Vec::new();
        if let Ok(entries) = fs::read_dir(common.join("worktrees")) {
            for entry in entries.flatten() {
                let admin = entry.path();
                let Ok(text) = fs::read_to_string(admin.join("gitdir")) else {
                    continue;
                };
                let dot_git = resolve(&admin, text.trim());
                let Some(path) = dot_git.parent() else {
                    continue;
                };
                // A registered worktree whose directory is gone is prunable,
                // not a thread.
                let Ok(path) = fs::canonicalize(path) else {
                    continue;
                };
                linked.push(Root {
                    name: dir_name(&path),
                    path,
                    primary: false,
                    branch: head_branch(&admin.join("HEAD")),
                });
            }
        }
        linked.sort_by(|a, b| a.name.cmp(&b.name).then(a.path.cmp(&b.path)));
        roots.extend(linked);

        Ok(Layout {
            primary,
            roots,
            here,
            stack_repo: true,
        })
    }

    /// The checkout pot runs in.
    pub fn current(&self) -> &Root {
        self.roots
            .iter()
            .find(|root| root.path == self.here)
            .unwrap_or(&self.roots[0])
    }

    /// The primary checkout.
    pub fn primary_root(&self) -> &Root {
        &self.roots[0]
    }

    /// Every checkout that holds a thread.
    pub fn threads(&self) -> Vec<&Root> {
        self.roots.iter().filter(|root| root.has_thread()).collect()
    }

    /// The checkout whose thread is named `name`, whether or not it holds a
    /// thread yet (the primary checkout before its first `pot up`). Two thread
    /// roots with one directory name are ambiguous.
    pub fn find(&self, name: &str) -> Result<Option<&Root>> {
        let found: Vec<&Root> = self.roots.iter().filter(|root| root.name == name).collect();
        match found.as_slice() {
            [] => Ok(None),
            [one] => Ok(Some(one)),
            many => bail!(
                "thread name '{name}' matches {} checkouts: {}\nhint: rename one of the directories, or run pot from inside the one you mean",
                many.len(),
                many.iter()
                    .map(|root| root.path.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }

    /// The thread named `name`, or the usage error `pot ls` resolves.
    pub fn thread(&self, name: &str) -> Result<&Root> {
        match self.find(name)? {
            Some(root) if root.has_thread() => Ok(root),
            _ => Err(ConfigError::UnknownThread {
                name: name.to_string(),
            }
            .into()),
        }
    }

    /// Threads still in the `threads/<name>` layout, in every checkout.
    pub fn legacy(&self) -> Vec<Legacy> {
        let mut found = Vec::new();
        for root in &self.roots {
            let mut names: Vec<String> = Vec::new();
            for dir in [root.path.join("threads"), root.path.join(".pot/threads")] {
                let Ok(entries) = fs::read_dir(&dir) else {
                    continue;
                };
                for entry in entries.flatten() {
                    if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                        let name = entry.file_name().to_string_lossy().into_owned();
                        if !names.contains(&name) {
                            names.push(name);
                        }
                    }
                }
            }
            names.sort();
            found.extend(names.into_iter().map(|name| Legacy {
                root: root.path.clone(),
                name,
            }));
        }
        found
    }

    /// Fail when any checkout still has the old layout.
    pub fn refuse_legacy(&self) -> Result<()> {
        let legacy = self.legacy();
        if legacy.is_empty() {
            return Ok(());
        }
        Err(ConfigError::LegacyLayout {
            threads: legacy
                .iter()
                .map(|thread| thread.dir().display().to_string())
                .collect(),
        }
        .into())
    }
}

/// The stack repo's common git directory, from the checkout's `.git`.
pub(crate) fn common_dir(root: &Path, dot_git: &Path) -> Result<PathBuf> {
    if dot_git.is_dir() {
        return Ok(dot_git.to_path_buf());
    }
    let text = fs::read_to_string(dot_git)
        .with_context(|| format!("cannot read {}", dot_git.display()))?;
    let Some(gitdir) = text.trim().strip_prefix("gitdir:") else {
        bail!("{} is not a gitdir file", dot_git.display());
    };
    let gitdir = resolve(root, gitdir.trim());
    match fs::read_to_string(gitdir.join("commondir")) {
        Ok(common) => {
            let common = resolve(&gitdir, common.trim());
            fs::canonicalize(&common)
                .with_context(|| format!("cannot resolve {}", common.display()))
        }
        Err(_) => Ok(gitdir),
    }
}

/// The primary checkout: the work tree of the common git directory.
pub(crate) fn main_worktree(common: &Path) -> Result<PathBuf> {
    if common.file_name().is_some_and(|name| name == ".git") {
        if let Some(parent) = common.parent() {
            return Ok(parent.to_path_buf());
        }
    }
    bail!(
        "cannot find the primary checkout of the stack repo at {}; pot needs the stack repo checked out in a working tree, not bare",
        common.display()
    )
}

/// The branch a `HEAD` file names, if it names one.
pub(crate) fn head_branch(head: &Path) -> Option<String> {
    let text = fs::read_to_string(head).ok()?;
    text.trim()
        .strip_prefix("ref: refs/heads/")
        .map(str::to_string)
}

/// `text` as a path, relative ones taken from `base` (git writes relative
/// paths with `worktree.useRelativePaths`).
fn resolve(base: &Path, text: &str) -> PathBuf {
    let path = Path::new(text);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        crate::config::normalize(&base.join(path))
    }
}

fn dir_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}
