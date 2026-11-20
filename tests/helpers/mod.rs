//! Fake `wt` / `devenv` binaries and a throwaway stack root.
//!
//! Each fake appends its argv to `$ARGV_LOG`, one argument per line, then a
//! `WORKTRUNK_CONFIG_PATH=<value>` line, then `---`. Behaviour comes from
//! `$LIST_JSON`, `$LIST_JSON_DIR`, `$LIST_EXIT`, `$SWITCH_JSON`,
//! `$SWITCH_OK_JSON`, `$SWITCH_EXIT`, `$SWITCH_FAIL_REPO`, `$FIXTURE_JSON`,
//! `$FIXTURE_EXIT`.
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
if [ "${1:-}" = "--version" ]; then
  case "$(basename "$0")" in
    *devenv*) printf '%s\n' "${DEVENV_VERSION:-devenv 2.4.0 (x86_64-linux)}" ;;
    *twig*)   printf '%s\n' "${TWIG_VERSION:-git-twig 0.5.0}" ;;
    *git*)    printf '%s\n' "${GIT_VERSION:-git version 2.50.0}" ;;
    *)        printf '%s\n' "${WT_VERSION:-wt 0.81.0}" ;;
  esac
  exit 0
fi
{
  printf '%s\n' "$0" "$@"
  printf 'WORKTRUNK_CONFIG_PATH=%s\n' "${WORKTRUNK_CONFIG_PATH-}"
  printf 'CWD=%s\n' "$(pwd)"
  printf '%s\n' '---'
} >> "$ARGV_LOG"

sub=other
for a in "$@"; do
  case "$a" in
    processes) sub=processes; break ;;
    list|switch|remove|clone) sub="$a"; break ;;
    new) sub=twig; break ;;
    rev-parse|status|rev-list|fetch|merge|rebase|checkout) sub="$a"; break ;;
  esac
done

# The repo a git call names through `-C <path>`, i.e. the basename.
repo_of() {
  prev=
  for arg in "$@"; do
    if [ "$prev" = "-C" ]; then basename "$arg"; return; fi
    prev="$arg"
  done
}

# One per-repo fixture from $GIT_FIXTURES_DIR, else the default.
fixture() {
  if [ -n "${GIT_FIXTURES_DIR:-}" ] && [ -f "$GIT_FIXTURES_DIR/$1.$2" ]; then
    cat "$GIT_FIXTURES_DIR/$1.$2"
  else
    printf '%s' "$3"
  fi
}

# One per-repo exit status from $GIT_FIXTURES_DIR, else 0.
fixture_exit() {
  if [ -n "${GIT_FIXTURES_DIR:-}" ] && [ -f "$GIT_FIXTURES_DIR/$1.$2" ]; then
    cat "$GIT_FIXTURES_DIR/$1.$2"
  else
    printf '0'
  fi
}

case "$sub" in
  processes)
    if [ "${PROCESSES_RUNNING:-0}" = "1" ]; then
      printf 'aweb  ready  ports: http:8080\n'
      exit 0
    fi
    printf 'No process manager is running. Start processes first with `devenv up -d`\n' >&2
    exit 1
    ;;
  clone)
    target=
    for a in "$@"; do target="$a"; done
    mkdir -p "$target/.git"
    exit 0
    ;;
  twig)
    # `new -b <branch> <path> <base>` or `new <path> <branch>`.
    if [ "${2:-}" = "-b" ]; then path=$4; else path=$3; fi
    mkdir -p "$path"
    exit 0
    ;;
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
    else
      printf '%s' '{"schema":2,"items":[]}'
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
    if [ -n "${SWITCH_OK_JSON:-}" ]; then cat "$SWITCH_OK_JSON"; fi
    exit 0
    ;;
  rev-parse)
    mode=
    name=
    prev=
    for arg in "$@"; do
      case "$arg" in
        --abbrev-ref) mode=head ;;
        --git-path) mode=gitpath ;;
      esac
      if [ "$prev" = "--git-path" ]; then name="$arg"; fi
      prev="$arg"
    done
    if [ "$mode" = gitpath ]; then
      printf '.git/%s\n' "$name"
      exit 0
    fi
    fixture "$(repo_of "$@")" head "main"
    printf '\n'
    exit 0
    ;;
  status)
    path=
    prev=
    for arg in "$@"; do
      if [ "$prev" = "-C" ]; then path="$arg"; fi
      prev="$arg"
    done
    case "$path" in
      */threads/*) fixture "$(basename "$path")" worktree-status "" ;;
      *) fixture "$(basename "$path")" clone-status "" ;;
    esac
    exit 0
    ;;
  rev-list)
    range=
    for arg in "$@"; do range="$arg"; done
    case "$range" in
      origin/*) fixture "$(repo_of "$@")" ahead "0" ;;
      *) fixture "$(repo_of "$@")" behind "0" ;;
    esac
    printf '\n'
    exit 0
    ;;
  fetch|merge|checkout)
    repo="$(repo_of "$@")"
    code="$(fixture_exit "$repo" "$sub-exit")"
    if [ "$code" != 0 ] && [ "$sub" != checkout ]; then
      printf 'error: %s exploded\n' "$sub" >&2
    fi
    exit "$code"
    ;;
  rebase)
    repo="$(repo_of "$@")"
    code="$(fixture_exit "$repo" rebase-exit)"
    if [ "$code" != 0 ]; then
      printf 'error: rebase failed\n' >&2
      if [ -f "${GIT_FIXTURES_DIR:-/dev/null}/$repo.rebase-leaves-state" ]; then
        path=
        prev=
        for arg in "$@"; do
          if [ "$prev" = "-C" ]; then path="$arg"; fi
          prev="$arg"
        done
        mkdir -p "$path/.git/rebase-merge"
      fi
    fi
    exit "$code"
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
    pub git: PathBuf,
    pub twig: PathBuf,
}

impl Stack {
    pub fn new() -> Stack {
        Stack::with_manifest(MANIFEST)
    }

    pub fn with_manifest(text: &str) -> Stack {
        let dir = tempfile::tempdir().expect("tempdir");
        fs::write(dir.path().join("pot.toml"), text).expect("write manifest");
        fs::create_dir_all(dir.path().join(".pot")).expect("create .pot");
        for profile in manifest_profiles(text) {
            let profile_dir = dir.path().join("profiles").join(&profile);
            fs::create_dir_all(&profile_dir).expect("create profile dir");
            fs::write(profile_dir.join("devenv.yaml"), "inputs: {}\n").expect("write devenv.yaml");
            fs::write(profile_dir.join("devenv.nix"), "{ ... }:\n{\n}\n")
                .expect("write devenv.nix");
        }
        for repo in manifest_repos(text) {
            fs::create_dir_all(dir.path().join("repos").join(&repo).join(".git"))
                .expect("create fake canonical clone");
        }
        let wt = write_script(dir.path(), "fake-wt");
        let devenv = write_script(dir.path(), "fake-devenv");
        let git = write_script(dir.path(), "fake-git");
        let twig = write_script(dir.path(), "fake-twig");
        let log = dir.path().join("argv.log");
        Stack {
            dir,
            log,
            wt,
            devenv,
            git,
            twig,
        }
    }

    /// Remove a canonical clone so a test can prove `pot up` recreates it.
    pub fn remove_clone(&self, repo: &str) {
        let path = self.root().join("repos").join(repo);
        let _ = fs::remove_dir_all(path);
    }

    pub fn root(&self) -> &Path {
        self.dir.path()
    }

    /// A `wt` stand-in that deletes itself during a `switch`, so the next call
    /// cannot be spawned at all.
    pub fn vanishing_wt(&self) -> PathBuf {
        let path = self.root().join("vanishing-wt");
        fs::write(
            &path,
            r#"#!/bin/sh
{
  printf '%s\n' "$0" "$@"
  printf 'WORKTRUNK_CONFIG_PATH=%s\n' "${WORKTRUNK_CONFIG_PATH-}"
  printf 'CWD=%s\n' "$(pwd)"
  printf '%s\n' '---'
} >> "${ARGV_LOG:-/dev/null}"

for a in "$@"; do
  case "$a" in
    list) printf '%s' '{"schema":2,"items":[]}' ;;
    switch) rm -f "$0" ;;
  esac
done
exit 0
"#,
        )
        .expect("write vanishing wt");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
        }
        path
    }

    /// A file inside the root, for fixtures.
    pub fn write(&self, name: &str, contents: &str) -> PathBuf {
        let path = self.root().join(name);
        fs::write(&path, contents).expect("write fixture");
        path
    }

    /// Create the per-thread devenv project and its profile marker.
    pub fn project(&self, thread: &str, profile: &str) {
        let dir = self.root().join(".pot/threads").join(thread);
        fs::create_dir_all(&dir).expect("create project dir");
        fs::write(dir.join("profile"), format!("{profile}\n")).expect("write profile marker");
    }

    /// Create `threads/<thread>/<repo>` for each repo, with a `.git` marker so
    /// the worktree checks in `pull` see a checkout. Other commands derive the
    /// state from worktrunk fixtures and ignore the marker.
    pub fn thread(&self, thread: &str, repos: &[&str]) {
        for repo in repos {
            fs::create_dir_all(
                self.root()
                    .join("threads")
                    .join(thread)
                    .join(repo)
                    .join(".git"),
            )
            .expect("create thread dir");
        }
    }

    /// Create plain `threads/<thread>/<repo>` directories with no `.git`, to
    /// model a stray directory that is not a worktree.
    pub fn bare_thread_dir(&self, thread: &str, repos: &[&str]) {
        for repo in repos {
            fs::create_dir_all(self.root().join("threads").join(thread).join(repo))
                .expect("create bare thread dir");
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

    /// Write per-repo git fixtures and return the directory to pass as
    /// `GIT_FIXTURES_DIR`. A name is `<repo>.<fixture>`: `head`,
    /// `clone-status`, `worktree-status`, `ahead`, `behind`, `fetch-exit`,
    /// `merge-exit`, `checkout-exit`, `rebase-exit`, and
    /// `rebase-leaves-state`.
    pub fn git_fixtures(&self, files: &[(&str, &str, &str)]) -> PathBuf {
        let dir = self.root().join("git");
        fs::create_dir_all(&dir).expect("create git fixture dir");
        for (repo, name, contents) in files {
            fs::write(dir.join(format!("{repo}.{name}")), contents).expect("write git fixture");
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
            .env("POT_GIT", &self.git)
            .env("POT_TWIG", &self.twig)
            .env("ARGV_LOG", &self.log)
            .env_remove("POT_ROOT")
            .env_remove("POT_QUIET")
            .env_remove("POT_NO_TUI")
            .env_remove("DEVENV_VERSION")
            .env_remove("WT_VERSION")
            .env_remove("TWIG_VERSION")
            .env_remove("GIT_VERSION")
            .env_remove("WORKTRUNK_CONFIG_PATH")
            .env_remove("FIXTURE_JSON")
            .env_remove("FIXTURE_EXIT")
            .env_remove("LIST_JSON")
            .env_remove("LIST_JSON_DIR")
            .env_remove("LIST_EXIT")
            .env_remove("SWITCH_JSON")
            .env_remove("SWITCH_OK_JSON")
            .env_remove("SWITCH_EXIT")
            .env_remove("PROCESSES_RUNNING")
            .env_remove("SWITCH_FAIL_REPO")
            .env_remove("GIT_FIXTURES_DIR");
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

/// The `worktree.changes` object of a schema-2 `wt list` item.
#[derive(Clone, Copy)]
pub struct Changes {
    pub staged: bool,
    pub modified: bool,
    pub untracked: bool,
    pub renamed: bool,
    pub deleted: bool,
    pub conflicted: bool,
}

impl Changes {
    pub const CLEAN: Changes = Changes {
        staged: false,
        modified: false,
        untracked: false,
        renamed: false,
        deleted: false,
        conflicted: false,
    };

    pub const MODIFIED: Changes = Changes {
        modified: true,
        ..Changes::CLEAN
    };

    pub const UNTRACKED: Changes = Changes {
        untracked: true,
        ..Changes::CLEAN
    };

    fn json(self) -> serde_json::Value {
        serde_json::json!({
            "staged": self.staged,
            "modified": self.modified,
            "untracked": self.untracked,
            "renamed": self.renamed,
            "deleted": self.deleted,
            "conflicted": self.conflicted,
            "diff": {"added": 0, "deleted": 0},
        })
    }
}

/// A real `wt list --format=json` schema-2 payload: envelope with `schema`,
/// `repo`, `collected`, `items`; the thread's worktree plus the main one.
pub fn list_payload(
    clone: &Path,
    worktree: &Path,
    branch: &str,
    ahead: i64,
    changes: Changes,
) -> String {
    let head = serde_json::json!({
        "sha": "74e3747ec6cd9934e785a27e0cb2d0c412145942",
        "short_sha": "74e3747",
        "subject": "init",
        "committed_at": "2026-10-27T08:21:56Z",
    });
    serde_json::json!({
        "schema": 2,
        "repo": {"default_branch": "main"},
        "collected": {"ci": false, "summary": false},
        "items": [
            {
                "branch": "main",
                "head": head,
                "worktree": {
                    "path": clone.display().to_string(),
                    "main": true,
                    "current": true,
                    "previous": true,
                    "detached": false,
                    "branch_mismatch": false,
                    "duplicate_branch": false,
                    "changes": Changes::CLEAN.json(),
                },
                "display": {"state": "is_main", "symbols": "^", "statusline": "main"},
            },
            {
                "branch": branch,
                "head": head,
                "worktree": {
                    "path": worktree.display().to_string(),
                    "main": false,
                    "current": false,
                    "previous": false,
                    "detached": false,
                    "branch_mismatch": true,
                    "duplicate_branch": false,
                    "changes": changes.json(),
                },
                "default_branch": {
                    "ahead": ahead,
                    "behind": 0,
                    "diff": {"added": 0, "deleted": 0},
                    "orphan": false,
                    "merge_conflicts": false,
                },
                "display": {
                    "state": if ahead > 0 {"ahead"} else {"empty"},
                    "symbols": if ahead > 0 {"↑"} else {"_"},
                    "statusline": branch,
                },
            },
        ],
    })
    .to_string()
}

/// Names declared as `[<section>.<name>]` in a test manifest.
fn manifest_section(text: &str, section: &str) -> Vec<String> {
    let prefix = format!("[{section}.");
    let mut names = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix(&prefix) {
            if let Some(name) = rest.strip_suffix(']') {
                names.push(name.to_string());
            }
        }
    }
    names
}

/// Repo names declared as `[repos.<name>]`, so the harness can pre-create the
/// canonical checkouts a real stack would already have.
fn manifest_repos(text: &str) -> Vec<String> {
    manifest_section(text, "repos")
}

fn manifest_profiles(text: &str) -> Vec<String> {
    manifest_section(text, "profiles")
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
