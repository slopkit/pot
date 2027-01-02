//! Fake `devenv`, `git` and twig binaries, and a throwaway stack root.
//!
//! Each fake appends its argv to `$ARGV_LOG`, one argument per line, then a
//! `CWD=<dir>` line, then `---`. Behaviour comes from `$FIXTURE_EXIT`,
//! `$PROCESSES_RUNNING`, and the per-repo files in `$GIT_FIXTURES_DIR`.
//!
//! A real stack (`Stack::real`) runs the real git instead of the fake one.

#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

pub const ONE_REPO: &str = r#"
[stack]
default_branch = "main"

[repos.rig]
url = "git@example.com:rig.git"

[profiles.chat]
repos = ["rig"]
"#;

pub fn stdout(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

pub fn stderr(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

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
    *)        printf '%s\n' "${GIT_VERSION:-git version 2.50.0}" ;;
  esac
  exit 0
fi
{
  printf '%s\n' "$0" "$@"
  printf 'CWD=%s\n' "$(pwd)"
  printf '%s\n' '---'
} >> "$ARGV_LOG"

sub=other
for a in "$@"; do
  case "$a" in
    processes) sub=processes; break ;;
    clone) sub="$a"; break ;;
    new) sub=twig; break ;;
    rev-parse|status|rev-list|fetch|merge|rebase|checkout|merge-base|switch|show-ref) sub="$a"; break ;;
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
    # A thread worktree reads `<repo>.worktree-head` first, so a test can
    # detach a worktree without detaching its canonical clone.
    repo="$(repo_of "$@")"
    case "$*" in
      */slopkit/pot/*) fixture "$repo" worktree-head "$(fixture "$repo" head "main")" ;;
      *) fixture "$repo" head "main" ;;
    esac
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
      */slopkit/pot/*) fixture "$(basename "$path")" worktree-status "" ;;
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
  merge-base|switch|show-ref)
    # `merge-base --is-ancestor`, `switch <branch>`, `show-ref --verify`:
    # exit status only, from `<repo>.<verb>-exit`, else 0.
    exit "$(fixture_exit "$(repo_of "$@")" "$sub-exit")"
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
    exit "${FIXTURE_EXIT:-0}"
    ;;
esac
"#;

/// One invocation of a fake binary, as recorded in the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub argv: Vec<String>,
    pub cwd: String,
}

/// A temp stack root plus the fake binaries that serve it.
///
/// A real stack (`Stack::real`) has real canonical clones, and its `pot`
/// command runs the real `git` with a private global config, so worktree,
/// status, and copy tests check pot against git itself.
pub struct Stack {
    dir: TempDir,
    root: PathBuf,
    pub log: PathBuf,
    pub devenv: PathBuf,
    pub git: PathBuf,
    pub twig: PathBuf,
    real: bool,
}

impl Stack {
    pub fn new() -> Stack {
        Stack::with_manifest(MANIFEST)
    }

    /// The default manifest, with real git repos as canonical clones.
    pub fn real() -> Stack {
        Stack::real_with_manifest(MANIFEST)
    }

    /// `text` as the manifest, with one real git repo per declared repo at
    /// `repos/<name>`: branch `main`, one commit with a README.
    pub fn real_with_manifest(text: &str) -> Stack {
        let mut stack = Stack::build(text, false);
        stack.real = true;
        let config = stack.dir.path().join("gitconfig");
        fs::write(
            &config,
            "[user]\n\tname = pot test\n\temail = pot@example.invalid\n\
             [init]\n\tdefaultBranch = main\n[commit]\n\tgpgsign = false\n",
        )
        .expect("write gitconfig");
        for repo in manifest_repos(text) {
            let path = stack.root().join("repos").join(&repo);
            stack.git(
                stack.root(),
                &["init", "-q", "-b", "main", &path.display().to_string()],
            );
            stack.commit(&path, "README", &format!("{repo}\n"), "init");
        }
        stack.init_stack_repo();
        stack
    }

    /// Make the stack root a git repo with pot.toml and profiles committed,
    /// so it can hold thread roots.
    fn init_stack_repo(&self) {
        let root = self.root();
        fs::write(root.join(".gitignore"), "/repos/\n/.pot/\n").expect("write .gitignore");
        self.git(root, &["init", "-q", "-b", "main", "."]);
        self.git(root, &["add", "-A"]);
        self.git(root, &["commit", "-q", "-m", "stack"]);
    }

    pub fn with_manifest(text: &str) -> Stack {
        Stack::build(text, true)
    }

    fn build(text: &str, fake_clones: bool) -> Stack {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("stack");
        fs::create_dir_all(&root).expect("create stack root");
        fs::write(root.join("pot.toml"), text).expect("write manifest");
        fs::create_dir_all(root.join(".pot")).expect("create .pot");
        for profile in manifest_profiles(text) {
            let profile_dir = root.join("profiles").join(&profile);
            fs::create_dir_all(&profile_dir).expect("create profile dir");
            // Every repo is an input, so `pot up` overrides each one.
            let mut yaml = String::from("inputs:\n");
            for repo in manifest_repos(text) {
                yaml.push_str(&format!(
                    "  {repo}:\n    url: path:../../repos/{repo}\n    flake: false\n"
                ));
            }
            fs::write(profile_dir.join("devenv.yaml"), yaml).expect("write devenv.yaml");
            fs::write(profile_dir.join("devenv.nix"), "{ ... }:\n{\n}\n")
                .expect("write devenv.nix");
        }
        if fake_clones {
            for repo in manifest_repos(text) {
                fs::create_dir_all(root.join("repos").join(&repo).join(".git"))
                    .expect("create fake canonical clone");
            }
        }
        let devenv = write_script(dir.path(), "fake-devenv");
        let git = write_script(dir.path(), "fake-git");
        let twig = write_script(dir.path(), "fake-twig");
        let log = dir.path().join("argv.log");
        Stack {
            dir,
            root,
            log,
            devenv,
            git,
            twig,
            real: false,
        }
    }

    /// The private global git config of a real stack.
    fn git_env(&self, cmd: &mut Command) {
        cmd.env("GIT_CONFIG_GLOBAL", self.dir.path().join("gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE");
    }

    /// Run the real git in `dir` and return its stdout; panics on failure.
    pub fn git(&self, dir: &Path, args: &[&str]) -> String {
        let mut cmd = Command::new("git");
        cmd.arg("-C").arg(dir).args(args);
        self.git_env(&mut cmd);
        let out = cmd.output().expect("run git");
        assert!(
            out.status.success(),
            "git {args:?} in {} failed:\n{}",
            dir.display(),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// Write `file` in `dir`, stage it, and commit it with `message`.
    pub fn commit(&self, dir: &Path, file: &str, contents: &str, message: &str) -> String {
        let path = dir.join(file);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(&path, contents).expect("write file");
        self.git(dir, &["add", "--", file]);
        self.git(dir, &["commit", "-q", "-m", message]);
        self.git(dir, &["rev-parse", "HEAD"])
    }

    /// The canonical clone of `repo`.
    pub fn clone_dir(&self, repo: &str) -> PathBuf {
        self.root().join("repos").join(repo)
    }

    /// This stack's private `$XDG_DATA_HOME`.
    pub fn data_home(&self) -> PathBuf {
        self.dir.path().join("data")
    }

    /// The default `threads_dir`: `$XDG_DATA_HOME/slopkit/pot/<stack>`.
    pub fn threads_dir(&self) -> PathBuf {
        self.data_home().join("slopkit/pot/stack")
    }

    /// The checkout that holds `thread`: `<threads_dir>/<thread>`.
    pub fn thread_root(&self, thread: &str) -> PathBuf {
        self.threads_dir().join(thread)
    }

    /// `<thread root>/repos/<repo>`.
    pub fn worktree(&self, thread: &str, repo: &str) -> PathBuf {
        self.thread_root(thread).join("repos").join(repo)
    }

    /// Add a real stack worktree for `thread` on `stack/<thread>`, as
    /// `pot new` would, without any repo worktrees.
    pub fn real_root(&self, thread: &str) -> PathBuf {
        let path = self.thread_root(thread);
        if !path.exists() {
            fs::create_dir_all(self.threads_dir()).expect("create threads dir");
            self.git(
                self.root(),
                &[
                    "worktree",
                    "add",
                    "-q",
                    "-b",
                    &format!("stack/{thread}"),
                    &path.display().to_string(),
                    "HEAD",
                ],
            );
        }
        path
    }

    /// A real thread root for `thread` plus a worktree of each repo at
    /// `<root>/repos/<repo>` on a new branch `stack/<thread>`, as `pot up`
    /// would.
    pub fn real_thread(&self, thread: &str, repos: &[&str]) {
        self.real_root(thread);
        for repo in repos {
            let path = self.worktree(thread, repo);
            fs::create_dir_all(path.parent().expect("parent")).expect("create thread dir");
            self.git(
                &self.clone_dir(repo),
                &[
                    "worktree",
                    "add",
                    "-q",
                    "-b",
                    &format!("stack/{thread}"),
                    &path.display().to_string(),
                    "main",
                ],
            );
        }
    }

    /// Remove a canonical clone so a test can prove `pot up` recreates it.
    pub fn remove_clone(&self, repo: &str) {
        let path = self.root().join("repos").join(repo);
        let _ = fs::remove_dir_all(path);
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The temp directory around the stack root and its threads.
    pub fn base(&self) -> &Path {
        self.dir.path()
    }

    /// A file beside the stack root, for fixtures.
    pub fn write(&self, name: &str, contents: &str) -> PathBuf {
        let path = self.dir.path().join(name);
        fs::write(&path, contents).expect("write fixture");
        path
    }

    /// Write the thread's profile marker, `<thread root>/.pot/profile`.
    pub fn project(&self, thread: &str, profile: &str) {
        let dir = self.thread_root(thread).join(".pot");
        fs::create_dir_all(&dir).expect("create project dir");
        fs::write(dir.join("profile"), format!("{profile}\n")).expect("write profile marker");
    }

    /// Write the primary checkout's profile marker, so it holds a thread.
    pub fn primary_project(&self, profile: &str) {
        let dir = self.root().join(".pot");
        fs::create_dir_all(&dir).expect("create project dir");
        fs::write(dir.join("profile"), format!("{profile}\n")).expect("write profile marker");
    }

    /// A fake thread root: the stack worktree registered on disk the way git
    /// records it (`.git/worktrees/<thread>`), with the stack's pot.toml and
    /// profiles, and `repos/<repo>/.git` for each repo so the worktree checks
    /// in `pull` see a checkout.
    pub fn thread(&self, thread: &str, repos: &[&str]) {
        let root = self.fake_root(thread);
        for repo in repos {
            fs::create_dir_all(root.join("repos").join(repo).join(".git"))
                .expect("create thread dir");
        }
    }

    /// A fake thread root with plain `repos/<repo>` directories and no `.git`,
    /// to model a stray directory that is not a worktree.
    pub fn bare_thread_dir(&self, thread: &str, repos: &[&str]) {
        let root = self.fake_root(thread);
        for repo in repos {
            fs::create_dir_all(root.join("repos").join(repo)).expect("create bare thread dir");
        }
    }

    fn fake_root(&self, thread: &str) -> PathBuf {
        let stack = self.root();
        let git_dir = stack.join(".git");
        if !git_dir.exists() {
            fs::create_dir_all(git_dir.join("worktrees")).expect("create stack .git");
            fs::write(git_dir.join("HEAD"), "ref: refs/heads/main\n").expect("write HEAD");
        }
        let root = self.thread_root(thread);
        let admin = git_dir.join("worktrees").join(thread);
        if !admin.exists() {
            fs::create_dir_all(&admin).expect("create worktree admin dir");
            fs::create_dir_all(&root).expect("create thread root");
            fs::write(
                admin.join("gitdir"),
                format!("{}\n", root.join(".git").display()),
            )
            .expect("write gitdir");
            fs::write(admin.join("commondir"), "../..\n").expect("write commondir");
            fs::write(
                admin.join("HEAD"),
                format!("ref: refs/heads/stack/{thread}\n"),
            )
            .expect("write HEAD");
            fs::write(root.join(".git"), format!("gitdir: {}\n", admin.display()))
                .expect("write .git file");
            copy_tree(&stack.join("pot.toml"), &root.join("pot.toml"));
            copy_tree(&stack.join("profiles"), &root.join("profiles"));
        }
        root
    }

    /// Write per-repo git fixtures and return the directory to pass as
    /// `GIT_FIXTURES_DIR`. A name is `<repo>.<fixture>`: `head`,
    /// `clone-status`, `worktree-status`, `ahead`, `behind`, `fetch-exit`,
    /// `merge-exit`, `checkout-exit`, `rebase-exit`, and
    /// `rebase-leaves-state`.
    pub fn git_fixtures(&self, files: &[(&str, &str, &str)]) -> PathBuf {
        let dir = self.dir.path().join("git");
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
            .env("POT_DEVENV", &self.devenv)
            .env("POT_GIT", &self.git)
            .env("POT_TWIG", &self.twig)
            .env("ARGV_LOG", &self.log)
            .env("XDG_DATA_HOME", self.data_home())
            .env("DO_NOT_TRACK", "1")
            .env_remove("POT_ROOT")
            .env_remove("POT_QUIET")
            .env_remove("POT_NO_TUI")
            .env_remove("DEVENV_VERSION")
            .env_remove("TWIG_VERSION")
            .env_remove("GIT_VERSION")
            .env_remove("FIXTURE_EXIT")
            .env_remove("PROCESSES_RUNNING")
            .env_remove("GIT_FIXTURES_DIR");
        if self.real {
            cmd.env_remove("POT_GIT");
            self.git_env(&mut cmd);
        }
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
        let mut cwd = String::new();
        for line in text.lines() {
            if line == "---" {
                calls.push(Call {
                    argv: std::mem::take(&mut argv),
                    cwd: std::mem::take(&mut cwd),
                });
            } else if let Some(value) = line.strip_prefix("CWD=") {
                cwd = value.to_string();
            } else {
                argv.push(line.to_string());
            }
        }
        calls
    }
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
    write_program(&path, SCRIPT.as_bytes());
    path
}

/// Write an executable that a test runs next. A child process writes it: were
/// it this process, a child that another test's thread is just starting would
/// hold a copy of the open file, and Linux runs no file that is open for
/// writing (`Text file busy`).
pub fn write_program(path: &Path, contents: &[u8]) {
    use std::io::Write;
    let mut child = Command::new("sh")
        .args(["-c", "cat >\"$1\" && chmod 755 \"$1\"", "sh"])
        .arg(path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .expect("run sh");
    let mut stdin = child.stdin.take().expect("stdin");
    stdin.write_all(contents).expect("write program");
    drop(stdin);
    assert!(child.wait().expect("wait for sh").success());
}

/// Copy a file or a directory tree.
pub fn copy_tree(from: &Path, to: &Path) {
    if from.is_dir() {
        fs::create_dir_all(to).expect("create dir");
        for entry in fs::read_dir(from).expect("read dir").flatten() {
            copy_tree(&entry.path(), &to.join(entry.file_name()));
        }
    } else if from.is_file() {
        fs::copy(from, to).expect("copy file");
    }
}
