//! Manifest parsing and profile resolution.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

/// A parsed `pot.toml`, with every path made absolute against the root.
#[derive(Debug, Clone)]
pub struct Manifest {
    pub root: PathBuf,
    pub stack: Stack,
    pub repos: BTreeMap<String, Repo>,
    pub profiles: BTreeMap<String, Profile>,
}

#[derive(Debug, Clone)]
pub struct Stack {
    pub default_branch: String,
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
        // paths) is compared with worktrunk's absolute paths, so a symlinked
        // or `..`-containing root must not survive into the manifest.
        let root = fs::canonicalize(&requested)
            .with_context(|| format!("cannot resolve {}", requested.display()))?;
        let path = root.join("pot.toml");
        let text =
            fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))?;
        let raw: RawManifest =
            toml::from_str(&text).with_context(|| format!("cannot parse {}", path.display()))?;

        let stack = Stack {
            default_branch: raw.stack.default_branch,
        };

        let mut repos = BTreeMap::new();
        for (name, raw_repo) in raw.repos {
            let clone = raw_repo.clone.unwrap_or_else(|| format!("repos/{name}"));
            let base_ref = raw_repo
                .base_ref
                .unwrap_or_else(|| stack.default_branch.clone());
            repos.insert(
                name,
                Repo {
                    url: raw_repo.url,
                    clone: root.join(clone),
                    base_ref,
                },
            );
        }

        let mut profiles = BTreeMap::new();
        for (name, raw_profile) in raw.profiles {
            let devenv_dir = raw_profile
                .devenv_dir
                .unwrap_or_else(|| format!("profiles/{name}"));
            profiles.insert(
                name,
                Profile {
                    repos: raw_profile.repos,
                    devenv_dir: root.join(devenv_dir),
                },
            );
        }

        Ok(Manifest {
            root,
            stack,
            repos,
            profiles,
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
            repos,
        })
    }
}

/// A profile resolved against the manifest: every path is absolute.
#[derive(Debug, Clone)]
pub struct Resolved {
    pub name: String,
    pub devenv_dir: PathBuf,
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
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConfigError::MissingManifest { path } => {
                write!(f, "no pot.toml at {}", path.display())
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
            ConfigError::UnknownProfile { .. } => Some("run `pot ls` to list profiles"),
            ConfigError::UnknownRepo { .. } => {
                Some("declare the repo under [repos.<name>] in pot.toml")
            }
            ConfigError::UnknownThread { .. } => Some("run `pot ls` to list threads"),
            ConfigError::InvalidThread { .. } => {
                Some("thread names may contain letters, digits, '.', '_' and '-'")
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
struct RawManifest {
    stack: RawStack,
    #[serde(default)]
    repos: BTreeMap<String, RawRepo>,
    #[serde(default)]
    profiles: BTreeMap<String, RawProfile>,
}

#[derive(Debug, Deserialize)]
struct RawStack {
    default_branch: String,
}

#[derive(Debug, Deserialize)]
struct RawRepo {
    url: String,
    clone: Option<String>,
    #[serde(rename = "ref")]
    base_ref: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawProfile {
    repos: Vec<String>,
    devenv_dir: Option<String>,
}
