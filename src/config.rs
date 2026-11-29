//! Manifest parsing and profile resolution.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

/// A parsed `pot.toml`, with every path made absolute against the root.
#[derive(Debug, Clone)]
pub struct Manifest {
    pub root: PathBuf,
    pub stack: Stack,
    pub repos: BTreeMap<String, Repo>,
    pub profiles: BTreeMap<String, Profile>,
    /// Deprecations found while loading, for the caller to print once.
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Stack {
    pub default_branch: String,
    pub worktree_backend: WorktreeBackend,
}

/// How pot creates thread worktrees. `git` (the default) runs
/// `git worktree add`; `twig` creates them with copy-on-write from a nearby
/// checkout. Both produce ordinary linked worktrees, so inspection and removal
/// are the same for either.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WorktreeBackend {
    #[default]
    Git,
    Twig,
}

impl WorktreeBackend {
    pub fn as_str(self) -> &'static str {
        match self {
            WorktreeBackend::Git => "git",
            WorktreeBackend::Twig => "twig",
        }
    }

    /// The backend and whether the value is the deprecated `worktrunk` alias.
    fn parse(value: &str) -> Option<(WorktreeBackend, bool)> {
        match value {
            "git" => Some((WorktreeBackend::Git, false)),
            "worktrunk" => Some((WorktreeBackend::Git, true)),
            "twig" => Some((WorktreeBackend::Twig, false)),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Repo {
    pub url: String,
    pub clone: PathBuf,
    pub base_ref: String,
}

#[derive(Debug, Clone)]
pub struct Profile {
    pub repos: Vec<String>,
    pub devenv_dir: PathBuf,
    /// Optional thread whose worktrees seed new threads of this profile with
    /// gitignored files.
    pub copy_ignored_from: Option<String>,
    /// Gitignore-syntax patterns, relative to each repo root, that the seed
    /// copy leaves out.
    pub copy_exclude: Vec<String>,
}

impl Manifest {
    /// Read `<root>/pot.toml`.
    pub fn load(root: &Path) -> Result<Manifest> {
        let requested = std::path::absolute(root)?;
        let missing = requested.join("pot.toml");
        if !missing.is_file() {
            return Err(ConfigError::MissingManifest { path: missing }.into());
        }
        // Canonicalize once here: every derived path (thread dirs, worktree
        // paths) is compared with git's absolute worktree paths, so a symlinked
        // or `..`-containing root must not survive into the manifest.
        let root = fs::canonicalize(&requested)
            .with_context(|| format!("cannot resolve {}", requested.display()))?;
        let path = root.join("pot.toml");
        let text =
            fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))?;
        let raw: RawManifest = toml::from_str(&text).map_err(|err| ConfigError::Parse {
            path: path.clone(),
            detail: err.to_string(),
        })?;

        if raw.stack.default_branch.trim().is_empty() {
            return Err(invalid(
                &path,
                "[stack].default_branch must not be empty".to_string(),
            ));
        }
        let mut warnings = Vec::new();
        let worktree_backend = match raw.stack.worktree_backend.as_deref() {
            None => WorktreeBackend::Git,
            Some(value) => {
                let (backend, deprecated) = WorktreeBackend::parse(value).ok_or_else(|| {
                    invalid(
                        &path,
                        format!(
                            "[stack].worktree_backend must be \"git\" or \"twig\", got \"{value}\""
                        ),
                    )
                })?;
                if deprecated {
                    warnings.push(format!(
                        "[stack].worktree_backend = \"worktrunk\" is deprecated and means \"git\"; \
                         write \"git\" (or drop the key) in {}",
                        path.display()
                    ));
                }
                backend
            }
        };
        let stack = Stack {
            default_branch: raw.stack.default_branch,
            worktree_backend,
        };

        let mut repos = BTreeMap::new();
        for (name, raw_repo) in raw.repos {
            if !is_plain_name(&name) {
                return Err(invalid(
                    &path,
                    format!(
                        "repo name '{name}' must contain only letters, digits, '.', '_' and '-', \
                         and must not start with '.'"
                    ),
                ));
            }
            if raw_repo.url.trim().is_empty() {
                return Err(invalid(&path, format!("repo '{name}' has an empty url")));
            }
            let clone_text = raw_repo.clone.unwrap_or_else(|| format!("repos/{name}"));
            if !is_relative_path(&clone_text) {
                return Err(invalid(
                    &path,
                    format!(
                        "repo '{name}' clone must be a relative path without '..': '{clone_text}'"
                    ),
                ));
            }
            let base_ref = raw_repo
                .base_ref
                .unwrap_or_else(|| stack.default_branch.clone());
            if base_ref.trim().is_empty() {
                return Err(invalid(&path, format!("repo '{name}' has an empty ref")));
            }
            repos.insert(
                name,
                Repo {
                    url: raw_repo.url,
                    clone: root.join(clone_text),
                    base_ref,
                },
            );
        }

        let mut profiles = BTreeMap::new();
        for (name, raw_profile) in raw.profiles {
            if !is_plain_name(&name) {
                return Err(invalid(
                    &path,
                    format!(
                        "profile name '{name}' must contain only letters, digits, '.', '_' and '-', \
                         and must not start with '.'"
                    ),
                ));
            }
            if raw_profile.repos.is_empty() {
                return Err(invalid(&path, format!("profile '{name}' lists no repos")));
            }
            let mut seen = BTreeSet::new();
            for repo in &raw_profile.repos {
                if !seen.insert(repo.clone()) {
                    return Err(invalid(
                        &path,
                        format!("profile '{name}' lists repo '{repo}' twice"),
                    ));
                }
            }
            let devenv_text = raw_profile
                .devenv_dir
                .unwrap_or_else(|| format!("profiles/{name}"));
            if !is_relative_path(&devenv_text) {
                return Err(invalid(
                    &path,
                    format!(
                        "profile '{name}' devenv_dir must be a relative path without '..': \
                         '{devenv_text}'"
                    ),
                ));
            }
            let copy_ignored_from = match raw_profile.copy_ignored_from {
                Some(seed) if !is_plain_name(&seed) => {
                    return Err(invalid(
                        &path,
                        format!(
                            "profile '{name}' copy_ignored_from '{seed}' must contain only letters, digits, '.', '_' and '-', and must not start with '.'"
                        ),
                    ))
                }
                other => other,
            };
            let copy_exclude = raw_profile.copy_exclude.unwrap_or_default();
            if !copy_exclude.is_empty() && copy_ignored_from.is_none() {
                return Err(invalid(
                    &path,
                    format!(
                        "profile '{name}' sets copy_exclude without copy_ignored_from; \
                         copy_exclude only narrows the seed copy"
                    ),
                ));
            }
            if let Err(detail) = check_patterns(&copy_exclude) {
                return Err(invalid(
                    &path,
                    format!("profile '{name}' copy_exclude: {detail}"),
                ));
            }
            profiles.insert(
                name,
                Profile {
                    repos: raw_profile.repos,
                    devenv_dir: root.join(devenv_text),
                    copy_ignored_from,
                    copy_exclude,
                },
            );
        }

        Ok(Manifest {
            root,
            stack,
            repos,
            profiles,
            warnings,
        })
    }

    /// Walk up from `start` until a directory containing `pot.toml` is found.
    pub fn discover(start: &Path) -> Result<Manifest> {
        let start = std::path::absolute(start)?;
        for dir in start.ancestors() {
            if dir.join("pot.toml").is_file() {
                return Manifest::load(dir);
            }
        }
        Err(ConfigError::MissingManifest {
            path: start.join("pot.toml"),
        }
        .into())
    }

    /// Resolve a profile into absolute paths, preserving manifest order.
    pub fn profile(&self, name: &str) -> Result<Resolved> {
        let profile = match self.profiles.get(name) {
            Some(profile) => profile,
            None => {
                return Err(ConfigError::UnknownProfile {
                    name: name.to_string(),
                    known: self.profiles.keys().cloned().collect(),
                    manifest: self.root.join("pot.toml"),
                }
                .into())
            }
        };

        let mut repos = Vec::with_capacity(profile.repos.len());
        for repo_name in &profile.repos {
            let repo = match self.repos.get(repo_name) {
                Some(repo) => repo,
                None => {
                    return Err(ConfigError::UnknownRepo {
                        profile: name.to_string(),
                        name: repo_name.clone(),
                        known: self.repos.keys().cloned().collect(),
                        manifest: self.root.join("pot.toml"),
                    }
                    .into())
                }
            };
            repos.push(ResolvedRepo {
                name: repo_name.clone(),
                clone: repo.clone.clone(),
                base_ref: repo.base_ref.clone(),
            });
        }

        Ok(Resolved {
            name: name.to_string(),
            devenv_dir: profile.devenv_dir.clone(),
            copy_ignored_from: profile.copy_ignored_from.clone(),
            copy_exclude: profile.copy_exclude.clone(),
            repos,
        })
    }
}

/// True when `name` is one path component pot will accept as a repo, profile,
/// or thread name: only `[A-Za-z0-9._-]`, and no leading dot.
pub fn is_plain_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Reject a pattern list the gitignore matcher cannot build, naming the
/// pattern.
fn check_patterns(patterns: &[String]) -> std::result::Result<(), String> {
    for pattern in patterns {
        if pattern.trim().is_empty() {
            return Err("patterns must not be empty".to_string());
        }
        let mut builder = ignore::gitignore::GitignoreBuilder::new("/");
        if let Err(err) = builder.add_line(None, pattern) {
            return Err(format!("invalid pattern {pattern:?}: {err}"));
        }
    }
    Ok(())
}

/// True when `text` is a relative path that stays below the manifest root.
/// `.` components are allowed; `..` and absolute paths are not.
fn is_relative_path(text: &str) -> bool {
    if text.trim().is_empty() {
        return false;
    }
    let path = Path::new(text);
    !path.is_absolute()
        && path
            .components()
            .all(|component| matches!(component, Component::CurDir | Component::Normal(_)))
}

fn invalid(path: &Path, detail: String) -> anyhow::Error {
    ConfigError::InvalidConfig {
        detail,
        manifest: path.to_path_buf(),
    }
    .into()
}

/// A profile resolved against the manifest: every path is absolute.
#[derive(Debug, Clone)]
pub struct Resolved {
    pub name: String,
    pub devenv_dir: PathBuf,
    pub copy_ignored_from: Option<String>,
    pub copy_exclude: Vec<String>,
    pub repos: Vec<ResolvedRepo>,
}

#[derive(Debug, Clone)]
pub struct ResolvedRepo {
    pub name: String,
    pub clone: PathBuf,
    pub base_ref: String,
}

/// Errors caused by the manifest or the command line, not by a subprocess.
///
/// These map to exit code 2.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigError {
    MissingManifest {
        path: PathBuf,
    },
    Parse {
        path: PathBuf,
        detail: String,
    },
    InvalidConfig {
        detail: String,
        manifest: PathBuf,
    },
    ProfileIncomplete {
        dir: PathBuf,
        detail: String,
    },
    UnknownProfile {
        name: String,
        known: Vec<String>,
        manifest: PathBuf,
    },
    UnknownRepo {
        profile: String,
        name: String,
        known: Vec<String>,
        manifest: PathBuf,
    },
    UnknownThread {
        name: String,
    },
    InvalidThread {
        name: String,
    },
    SeedIsSelf {
        thread: String,
    },
    RepoNotInProfile {
        profile: String,
        repo: String,
        repos: Vec<String>,
        manifest: PathBuf,
    },
    InvalidRef {
        repo: String,
        base_ref: String,
    },
    PullNeedsTerminal,
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConfigError::MissingManifest { path } => {
                write!(f, "no pot.toml at {}", path.display())
            }
            ConfigError::Parse { path, detail } => {
                write!(f, "cannot parse {}: {detail}", path.display())
            }
            ConfigError::InvalidConfig { detail, manifest } => {
                write!(f, "{detail}; manifest: {}", manifest.display())
            }
            ConfigError::ProfileIncomplete { dir, detail } => {
                write!(f, "profile {}: {detail}", dir.display())
            }
            ConfigError::UnknownProfile {
                name,
                known,
                manifest,
            } => write!(
                f,
                "unknown profile '{name}' (known profiles: {}); manifest: {}",
                known.join(", "),
                manifest.display()
            ),
            ConfigError::UnknownRepo {
                profile,
                name,
                known,
                manifest,
            } => write!(
                f,
                "unknown repo '{name}' in profile '{profile}' (known repos: {}); manifest: {}",
                known.join(", "),
                manifest.display()
            ),
            ConfigError::UnknownThread { name } => write!(f, "unknown thread '{name}'"),
            ConfigError::InvalidThread { name } => write!(f, "invalid thread '{name}'"),
            ConfigError::SeedIsSelf { thread } => write!(
                f,
                "thread '{thread}' cannot be its own copy_ignored_from seed"
            ),
            ConfigError::RepoNotInProfile {
                profile,
                repo,
                repos,
                manifest,
            } => write!(
                f,
                "repo '{repo}' is not in profile '{profile}' (profile repos: {}); manifest: {}",
                repos.join(", "),
                manifest.display()
            ),
            ConfigError::InvalidRef { repo, base_ref } => write!(
                f,
                "repo '{repo}' has an invalid ref '{base_ref}'; a ref must not be empty, start with '-', or contain whitespace"
            ),
            ConfigError::PullNeedsTerminal => {
                write!(f, "`pot pull` with no argument needs a terminal on stdin")
            }
        }
    }
}

impl ConfigError {
    /// One actionable line for the CLI to print after the error.
    pub fn hint(&self) -> Option<&'static str> {
        match self {
            ConfigError::MissingManifest { .. } => {
                Some("run from the stack root (the directory with pot.toml), or set POT_ROOT to it")
            }
            ConfigError::Parse { .. } | ConfigError::InvalidConfig { .. } => {
                Some("fix the named value in pot.toml; `pot doctor` reports the rest")
            }
            ConfigError::ProfileIncomplete { .. } => Some(
                "create the profile directory with devenv.nix and devenv.yaml; run `pot doctor`",
            ),
            ConfigError::UnknownProfile { .. } => Some("run `pot ls` to list profiles"),
            ConfigError::UnknownRepo { .. } => {
                Some("declare the repo under [repos.<name>] in pot.toml")
            }
            ConfigError::UnknownThread { .. } => Some("run `pot ls` to list threads"),
            ConfigError::InvalidThread { .. } => {
                Some("thread names may contain letters, digits, '.', '_' and '-'")
            }
            ConfigError::SeedIsSelf { .. } => {
                Some("name a different thread, or drop copy_ignored_from for this run")
            }
            ConfigError::RepoNotInProfile { .. } => Some(
                "pick one of the profile's repos, or add the repo to the profile in pot.toml",
            ),
            ConfigError::InvalidRef { .. } => Some(
                "set the repo's `ref` to a branch name in pot.toml, or drop it to use [stack].default_branch",
            ),
            ConfigError::PullNeedsTerminal => {
                Some("pass a profile, a profile and repo, or --all")
            }
        }
    }
}

impl std::error::Error for ConfigError {}

/// True when the error came from the manifest or usage, so the caller should
/// exit with code 2.
pub fn is_usage_error(err: &anyhow::Error) -> bool {
    err.downcast_ref::<ConfigError>().is_some()
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawManifest {
    stack: RawStack,
    #[serde(default)]
    repos: BTreeMap<String, RawRepo>,
    #[serde(default)]
    profiles: BTreeMap<String, RawProfile>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStack {
    default_branch: String,
    worktree_backend: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRepo {
    url: String,
    clone: Option<String>,
    #[serde(rename = "ref")]
    base_ref: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawProfile {
    repos: Vec<String>,
    devenv_dir: Option<String>,
    copy_ignored_from: Option<String>,
    copy_exclude: Option<Vec<String>>,
}
