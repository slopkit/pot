//! Threads that belong to a Pile Thread, with the real git against bare repos
//! and a stand-in for the `pile` program.
//!
//! `https://pile.test/…` and `https://gitlab.test/…` are bare repos on disk
//! that git finds through `url.<path>.insteadOf`, so the clones have the
//! addresses a stack would have.

mod helpers;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use helpers::Stack;
use serde_json::Value;

const BRANCH: &str = "thread/basket-1f0c33a2";
const PAGE: &str = "https://pile.test/acme/threads/019b6a3c-1111-7abc-8def-01231f0c33a2";

/// `rig` is on Pile, `ui` still on GitLab.
const MANIFEST: &str = r#"
[stack]
default_branch = "main"

[repos.rig]
url = "https://pile.test/acme/tools/rig.git"

[repos.ui]
url = "https://gitlab.test/acme/ui.git"

[profiles.chat]
repos = ["ui", "rig"]
devenv_dir = "profiles/chat"
"#;

/// Answers like `pile` does: exit 2 in a checkout of another server, 4 for a
/// Thread it does not know, 3 while `$SIGNED_OUT` is set.
const PILE: &str = r#"#!/bin/sh
printf '%s | %s\n' "$PWD" "$*" >> "$PILE_LOG"
case "$(git config remote.origin.url)" in
  https://pile.test/*) ;;
  *) echo 'Say which Thread: give its id.' >&2; exit 2 ;;
esac
if [ -n "${SIGNED_OUT:-}" ]; then echo 'Your sign-in ended. Run `pile login`.' >&2; exit 3; fi
case "$*" in *1f0c33a2|"repo list --json") ;; *) echo 'There is no Thread like that.' >&2; exit 4 ;; esac
case "$*" in
  "thread open "*) echo "$PAGE" ;;
  "thread show "*) cat "$PILE_VIEW" ;;
  "thread land --status --json "*) echo '{"state":"blocked","obstacles":[{"kind":"check","name":"test"}],"order":["r1"],"changed":null}' ;;
  "thread land --status "*) printf 'It cannot land yet:\n  ✗ The Check test failed.\n' ;;
  "repo list --json") echo '[{"id":"r0","path":"shop"},{"id":"r1","path":"tools/rig"}]' ;;
  *) echo "unexpected: $*" >&2; exit 1 ;;
esac
"#;

struct World {
    stack: Stack,
    pile: PathBuf,
    log: PathBuf,
    view: PathBuf,
}

impl World {
    fn new() -> World {
        let stack = Stack::real_with_manifest(MANIFEST);
        let servers = stack.base().join("servers");
        let config = stack.base().join("gitconfig");
        let mut text = std::fs::read_to_string(&config).expect("gitconfig");
        for host in ["pile.test", "gitlab.test"] {
            text.push_str(&format!(
                "[url \"{}/\"]\n\tinsteadOf = https://{host}/\n",
                servers.join(host).display()
            ));
        }
        std::fs::write(&config, text).expect("gitconfig");
        for (repo, url) in [
            ("rig", "pile.test/acme/tools/rig.git"),
            ("ui", "gitlab.test/acme/ui.git"),
        ] {
            let clone = stack.clone_dir(repo);
            let bare = servers.join(url);
            stack.git(
                stack.base(),
                &["clone", "-q", "--bare", &path(&clone), &path(&bare)],
            );
            stack.git(
                &clone,
                &["remote", "add", "origin", &format!("https://{url}")],
            );
            stack.git(&clone, &["fetch", "-q", "origin"]);
        }
        let pile = stack.write("fake-pile", PILE);
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&pile, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        }
        let view = stack.write(
            "view.json",
            &format!(
                r#"{{"id":"019b6a3c-1111-7abc-8def-01231f0c33a2","title":"The basket\u001b[2J","state":"waiting","repos":[{{"repo":"r1","branch":"{BRANCH}","head":"abc","landed":null}}]}}"#
            ),
        );
        let log = stack.base().join("pile.log");
        World {
            stack,
            pile,
            log,
            view,
        }
    }

    fn bare(&self, url: &str) -> PathBuf {
        self.stack.base().join("servers").join(url)
    }

    /// Somebody else pushes a commit to the Thread's branch on Pile.
    fn push_from_elsewhere(&self) -> String {
        let other = self.stack.base().join("other");
        let bare = self.bare("pile.test/acme/tools/rig.git");
        self.stack.git(
            self.stack.base(),
            &["clone", "-q", &path(&bare), &path(&other)],
        );
        self.stack.git(&other, &["switch", "-q", "-c", BRANCH]);
        let commit = self.stack.commit(&other, "fix", "fix\n", "fix");
        self.stack
            .git(&other, &["push", "-q", "origin", &format!("HEAD:{BRANCH}")]);
        commit
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = self.stack.pot(args);
        cmd.env("POT_PILE", &self.pile)
            .env("PILE_LOG", &self.log)
            .env("PILE_VIEW", &self.view)
            .env("PAGE", PAGE)
            .env("POT_QUIET", "1")
            .env_remove("SIGNED_OUT");
        cmd
    }

    fn pot(&self, args: &[&str]) -> Output {
        self.command(args).output().expect("run pot")
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.pot(args);
        assert!(out.status.success(), "pot {args:?}:\n{}", stderr(&out));
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// The commands `pile` got, without their directory.
    fn asked(&self) -> Vec<String> {
        std::fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| line.split_once(" | ").map(|(_, args)| args.to_string()))
            .collect()
    }
}

fn path(path: &Path) -> String {
    path.display().to_string()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn a_pile_thread_is_checked_out_with_the_commits_it_has() {
    let w = World::new();
    let fix = w.push_from_elsewhere();

    w.ok(&["new", "basket", "--profile", "chat", "--pile", "1f0c33a2"]);

    let rig = w.stack.worktree("basket", "rig");
    let ui = w.stack.worktree("basket", "ui");
    assert_eq!(w.stack.git(&rig, &["rev-parse", "HEAD"]), fix);
    assert_eq!(w.stack.git(&rig, &["branch", "--show-current"]), BRANCH);
    // The other server has no such branch, so it starts from the ref.
    assert_eq!(w.stack.git(&ui, &["branch", "--show-current"]), BRANCH);
    assert_eq!(
        w.stack.git(&ui, &["rev-parse", "HEAD"]),
        w.stack
            .git(&w.stack.clone_dir("ui"), &["rev-parse", "main"])
    );

    // Plain `git push` goes to the branch of the same name, also the first time.
    for (repo, dir) in [
        ("pile.test/acme/tools/rig.git", &rig),
        ("gitlab.test/acme/ui.git", &ui),
    ] {
        let commit = w.stack.commit(dir, "more", "more\n", "more");
        w.stack.git(dir, &["push", "-q"]);
        assert_eq!(
            w.stack.git(
                &w.bare(repo),
                &["rev-parse", &format!("refs/heads/{BRANCH}")]
            ),
            commit
        );
    }
}

#[test]
fn a_named_branch_works_without_pile() {
    let w = World::new();
    let fix = w.push_from_elsewhere();
    let mut cmd = w.command(&["new", "basket", "--profile", "chat", "--branch", BRANCH]);
    let out = cmd.env("POT_PILE", "/nowhere/pile").output().expect("run");
    assert!(out.status.success(), "{}", stderr(&out));
    let rig = w.stack.worktree("basket", "rig");
    assert_eq!(w.stack.git(&rig, &["rev-parse", "HEAD"]), fix);
}

#[test]
fn the_primary_checkout_can_hold_a_pile_thread() {
    let w = World::new();
    let fix = w.push_from_elsewhere();
    w.ok(&["up", "chat", "--branch", BRANCH]);
    let rig = w.stack.clone_dir("rig");
    assert_eq!(w.stack.git(&rig, &["rev-parse", "HEAD"]), fix);
    assert_eq!(
        w.stack
            .git(&rig, &["config", &format!("branch.{BRANCH}.merge")]),
        format!("refs/heads/{BRANCH}")
    );
}

#[test]
fn a_dry_run_shows_the_fetch_and_makes_nothing() {
    let w = World::new();
    w.push_from_elsewhere();
    let said = w.ok(&[
        "new",
        "basket",
        "--profile",
        "chat",
        "--branch",
        BRANCH,
        "--dry-run",
    ]);
    assert!(
        said.contains(&format!("refs/heads/{BRANCH}:refs/remotes/origin/{BRANCH}")),
        "{said}"
    );
    assert!(!w.stack.thread_root("basket").exists());
    let branches = w
        .stack
        .git(&w.stack.clone_dir("rig"), &["branch", "-a", "--list"]);
    assert!(!branches.contains(BRANCH), "{branches}");
}

#[test]
fn a_server_that_does_not_answer_stops_a_pile_thread_only() {
    let w = World::new();
    std::fs::remove_dir_all(w.bare("pile.test/acme/tools/rig.git")).expect("remove server");

    let out = w.pot(&["new", "basket", "--profile", "chat", "--branch", BRANCH]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("whether the Thread already has commits"),
        "{}",
        stderr(&out)
    );

    // An ordinary branch never needed the server.
    w.ok(&["new", "other", "--profile", "chat"]);
}

#[test]
fn an_unknown_pile_thread_leaves_nothing_behind() {
    let w = World::new();
    let out = w.pot(&["new", "basket", "--profile", "chat", "--pile", "deadbeef"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("no Pile Thread for deadbeef"),
        "{}",
        stderr(&out)
    );
    assert!(!w.stack.thread_root("basket").exists());
}

#[test]
fn landing_is_told_for_the_repos_on_pile() {
    let w = World::new();
    w.ok(&["new", "basket", "--profile", "chat", "--branch", BRANCH]);

    let text = w.ok(&["status", "basket", "--landing"]);
    assert!(
        text.contains("basket: The basket[2J (waiting)"),
        "no control characters: {text:?}"
    );
    assert!(text.contains(PAGE), "{text}");
    assert!(text.contains("✗ The Check test failed."), "{text}");

    let rows: Value =
        serde_json::from_str(&w.ok(&["status", "basket", "--landing", "--json"])).expect("json");
    assert_eq!(rows[0]["repo"], "rig");
    assert_eq!(rows[0]["pile"]["page"], PAGE);
    assert_eq!(rows[0]["pile"]["pushed"], "abc");
    assert_eq!(rows[0]["pile"]["landing"]["state"], "blocked");
    assert_eq!(rows[1]["repo"], "ui");
    assert_eq!(rows[1]["pile"], Value::Null);
}

#[test]
fn status_asks_pile_only_when_told_to() {
    let w = World::new();
    w.ok(&["new", "basket", "--profile", "chat", "--branch", BRANCH]);
    let rows: Value = serde_json::from_str(&w.ok(&["status", "basket", "--json"])).expect("json");
    assert!(rows[0].get("pile").is_none(), "{rows}");
    // Neither does a thread that is not on a Pile Thread's branch.
    w.ok(&["new", "other", "--profile", "chat"]);
    let rows: Value =
        serde_json::from_str(&w.ok(&["status", "other", "--landing", "--json"])).expect("json");
    assert_eq!(rows[0]["pile"], Value::Null);
    assert!(w.asked().is_empty(), "{:?}", w.asked());
}

#[test]
fn an_ended_sign_in_is_said_after_the_rows() {
    let w = World::new();
    w.ok(&["new", "basket", "--profile", "chat", "--branch", BRANCH]);
    let out = w
        .command(&["status", "basket", "--landing"])
        .env("SIGNED_OUT", "1")
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stdout).contains(BRANCH),
        "the rows"
    );
    assert!(
        stderr(&out).contains("Your sign-in ended"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn open_runs_pile_in_a_checkout_that_knows_the_thread() {
    let w = World::new();
    w.ok(&["new", "basket", "--profile", "chat", "--branch", BRANCH]);
    assert_eq!(w.ok(&["open", "basket"]).trim(), PAGE);

    w.ok(&["new", "other", "--profile", "chat"]);
    let out = w.pot(&["open", "other"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("on no branch of a Pile Thread"),
        "{}",
        stderr(&out)
    );
    // The primary checkout holds no thread here.
    assert_eq!(w.pot(&["open"]).status.code(), Some(2));
}

#[test]
fn a_repo_that_moved_is_named_until_its_clone_follows() {
    let w = World::new();
    let manifest = w.stack.root().join("pot.toml");
    let text = std::fs::read_to_string(&manifest).expect("manifest");
    std::fs::write(
        &manifest,
        text.replace("gitlab.test/acme/ui", "pile.test/acme/ui"),
    )
    .expect("manifest");
    let clone = w.stack.clone_dir("ui");
    w.stack.git(
        &clone,
        &[
            "remote",
            "set-url",
            "origin",
            "https://me:secret@gitlab.test/acme/ui.git",
        ],
    );
    let fix = format!(
        "git -C {} remote set-url origin https://pile.test/acme/ui.git",
        std::fs::canonicalize(&clone).expect("clone").display()
    );

    let doctor = w.pot(&["doctor"]);
    let said = String::from_utf8_lossy(&doctor.stdout).into_owned();
    assert!(said.contains(&fix), "{said}");
    assert!(!said.contains("secret"), "{said}");
    let pull = stderr(&w.pot(&["pull", "chat", "ui"]));
    assert!(pull.contains(&fix), "{pull}");

    w.stack.git(
        &clone,
        &["remote", "set-url", "origin", "git@pile.test:acme/ui"],
    );
    let doctor = w.pot(&["doctor"]);
    let said = String::from_utf8_lossy(&doctor.stdout).into_owned();
    assert!(!said.contains("set-url"), "one repository: {said}");
}
