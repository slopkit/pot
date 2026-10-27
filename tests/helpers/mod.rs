//! Fake `wt` / `devenv` binaries and a throwaway stack root.
//!
//! Each fake appends its argv to `$ARGV_LOG`, one argument per line, then a
//! `WORKTRUNK_CONFIG_PATH=<value>` line, then `---`. Behaviour comes from
//! `$LIST_JSON`, `$LIST_JSON_DIR`, `$LIST_EXIT`, `$SWITCH_JSON`,
//! `$SWITCH_EXIT`, `$SWITCH_FAIL_REPO`, `$FIXTURE_JSON`, `$FIXTURE_EXIT`.
//!
//! `$LIST_JSON_DIR` serves one fixture per repo, picked from the `-C` clone's
//! directory name: `<dir>/<repo>.json`.

#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

pub const MANIFEST: &str = r#"
[stack]
default_branch = "main"

[repos.rig]
url = "git@example.com:rig.git"

[repos.ui]
url = "git@example.com:ui.git"

[profiles.chat]
repos = ["rig", "ui"]
devenv_dir = "profiles/chat"
"#;

const SCRIPT: &str = r#"#!/bin/sh
: "${ARGV_LOG:=/dev/null}"
{
  printf '%s\n' "$0" "$@"
  printf 'WORKTRUNK_CONFIG_PATH=%s\n' "${WORKTRUNK_CONFIG_PATH-}"
  printf 'CWD=%s\n' "$(pwd)"
  printf '%s\n' '---'
} >> "$ARGV_LOG"

sub=other
for a in "$@"; do
  case "$a" in
    list|switch|remove) sub="$a"; break ;;
  esac
done

case "$sub" in
  list)
    if [ -n "${LIST_JSON_DIR:-}" ]; then
      clone=
      prev=
      for a in "$@"; do
        if [ "$prev" = "-C" ]; then clone="$a"; fi
        prev="$a"
      done
      cat "$LIST_JSON_DIR/$(basename "$clone").json"
    elif [ -n "${LIST_JSON:-}" ]; then
      cat "$LIST_JSON"
    fi
    exit "${LIST_EXIT:-0}"
    ;;
  switch)
    case "$*" in
      *"${SWITCH_FAIL_REPO:-@@never@@}"*)
        if [ -n "${SWITCH_JSON:-}" ]; then cat "$SWITCH_JSON"; fi
        printf 'error: switch exploded\n' >&2
        exit "${SWITCH_EXIT:-1}"
        ;;
    esac
    if [ -n "${SWITCH_JSON:-}" ]; then cat "$SWITCH_JSON"; fi
    exit 0
    ;;
  *)
    if [ -n "${FIXTURE_JSON:-}" ]; then cat "$FIXTURE_JSON"; fi
    exit "${FIXTURE_EXIT:-0}"
    ;;
esac
"#;

/// One invocation of a fake binary, as recorded in the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub argv: Vec<String>,
    pub worktrunk_config: String,
    pub cwd: String,
}

/// A temp stack root plus the two fake binaries that serve it.
pub struct Stack {
    dir: TempDir,
    pub log: PathBuf,
    pub wt: PathBuf,
    pub devenv: PathBuf,
}

impl Stack {
    pub fn new() -> Stack {
        Stack::with_manifest(MANIFEST)
    }

    pub fn with_manifest(text: &str) -> Stack {
        let dir = tempfile::tempdir().expect("tempdir");
        fs::write(dir.path().join("pot.toml"), text).expect("write manifest");
        fs::create_dir_all(dir.path().join(".pot")).expect("create .pot");
        fs::create_dir_all(dir.path().join("profiles/chat")).expect("create profile dir");
        let wt = write_script(dir.path(), "fake-wt");
        let devenv = write_script(dir.path(), "fake-devenv");
        let log = dir.path().join("argv.log");
        Stack {
            dir,
            log,
            wt,
            devenv,
        }
    }

    pub fn root(&self) -> &Path {
        self.dir.path()
    }

    /// A file inside the root, for fixtures.
    pub fn write(&self, name: &str, contents: &str) -> PathBuf {
        let path = self.root().join(name);
        fs::write(&path, contents).expect("write fixture");
        path
    }

    /// Create `threads/<thread>/<repo>` for each repo, so the directory-derived
    /// state sees a thread.
    pub fn thread(&self, thread: &str, repos: &[&str]) {
        for repo in repos {
            fs::create_dir_all(self.root().join("threads").join(thread).join(repo))
                .expect("create thread dir");
        }
    }

    /// Write one `wt list` fixture per repo and return the directory the fake
    /// `wt` reads from, to be passed as `LIST_JSON_DIR`.
    pub fn list_fixtures(&self, fixtures: &[(&str, String)]) -> PathBuf {
        let dir = self.root().join("lists");
        fs::create_dir_all(&dir).expect("create lists dir");
        for (repo, json) in fixtures {
            fs::write(dir.join(format!("{repo}.json")), json).expect("write list fixture");
        }
        dir
    }

    /// The `pot` binary, pointed at this stack and these fakes.
    pub fn pot(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_pot"));
        cmd.args(args)
            .current_dir(self.root())
            .env("POT_WT", &self.wt)
            .env("POT_DEVENV", &self.devenv)
            .env("ARGV_LOG", &self.log)
            .env_remove("POT_ROOT")
            .env_remove("WORKTRUNK_CONFIG_PATH")
            .env_remove("FIXTURE_JSON")
            .env_remove("FIXTURE_EXIT")
            .env_remove("LIST_JSON")
            .env_remove("LIST_JSON_DIR")
            .env_remove("LIST_EXIT")
            .env_remove("SWITCH_JSON")
            .env_remove("SWITCH_EXIT")
            .env_remove("SWITCH_FAIL_REPO");
        cmd
    }

    /// Every recorded call, in order. Empty when nothing ran.
    pub fn calls(&self) -> Vec<Call> {
        let text = match fs::read_to_string(&self.log) {
            Ok(text) => text,
            Err(_) => return Vec::new(),
        };

        let mut calls = Vec::new();
        let mut argv = Vec::new();
        let mut config = String::new();
        let mut cwd = String::new();
        for line in text.lines() {
            if line == "---" {
                calls.push(Call {
                    argv: std::mem::take(&mut argv),
                    worktrunk_config: std::mem::take(&mut config),
                    cwd: std::mem::take(&mut cwd),
                });
            } else if let Some(value) = line.strip_prefix("WORKTRUNK_CONFIG_PATH=") {
                config = value.to_string();
            } else if let Some(value) = line.strip_prefix("CWD=") {
                cwd = value.to_string();
            } else {
                argv.push(line.to_string());
            }
        }
        calls
    }

    pub fn config_path(&self) -> String {
        self.root()
            .join(".pot/worktrunk.toml")
            .display()
            .to_string()
    }
}

fn write_script(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, SCRIPT).expect("write fake script");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    path
}
