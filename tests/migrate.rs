mod helpers;

use std::path::{Path, PathBuf};

use helpers::{stderr, stdout, Stack};
use serde_json::Value;

const THREE_REPOS: &str = r#"
[stack]
default_branch = "main"

[repos.rig]
url = "git@example.com:rig.git"

[repos.ui]
url = "git@example.com:ui.git"

[repos.cram]
url = "git@example.com:cram.git"

[profiles.chat]
repos = ["rig", "ui", "cram"]
devenv_dir = "profiles/chat"
"#;

/// A thread in the old layout inside `root`: `threads/<name>/<repo>` worktrees
/// on `stack/<name>` from `clone_of(repo)`, and its devenv project under
/// `.pot/threads/<name>` with a marker, a lock, state data, and a generated
/// link that migration drops.
fn legacy(stack: &Stack, root: &Path, name: &str, repos: &[(&str, PathBuf)]) {
    for (repo, clone) in repos {
        let path = root.join("threads").join(name).join(repo);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        stack.git(
            clone,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                &format!("stack/{name}"),
                &path.display().to_string(),
                "main",
            ],
        );
    }
    let project = root.join(".pot/threads").join(name);
    std::fs::create_dir_all(project.join(".devenv/state/analytics")).expect("mkdir");
    std::fs::write(project.join("profile"), "chat\n").expect("marker");
    std::fs::write(project.join("devenv.lock"), "{}\n").expect("lock");
    std::fs::write(project.join(".devenv/state/analytics/db"), "rows\n").expect("state");
    std::fs::write(project.join(".devenv/gc-root"), "old\n").expect("generated");
}

fn branch(stack: &Stack, path: &Path) -> String {
    stack.git(path, &["rev-parse", "--abbrev-ref", "HEAD"])
}

fn status_rows(stack: &Stack, thread: &str) -> Vec<Value> {
    let out = stack
        .pot(&["status", thread, "--json"])
        .output()
        .expect("run pot");
    assert!(out.status.success(), "status:\n{}", stderr(&out));
    serde_json::from_str(&stdout(&out)).expect("JSON")
}

#[test]
fn a_thread_in_the_primary_checkout_moves_to_its_own_checkout() {
    let stack = Stack::real();
    let root = stack.root().to_path_buf();
    legacy(
        &stack,
        &root,
        "dev",
        &[
            ("rig", stack.clone_dir("rig")),
            ("ui", stack.clone_dir("ui")),
        ],
    );
    let old_rig = root.join("threads/dev/rig");
    stack.commit(&old_rig, "work.txt", "work\n", "thread work");
    std::fs::write(root.join("threads/dev/ui/scratch.txt"), "wip\n").expect("dirty");

    let dry = stack
        .pot(&["migrate", "--dry-run"])
        .output()
        .expect("run pot");
    assert!(dry.status.success(), "stderr:\n{}", stderr(&dry));
    let plan = stdout(&dry);
    assert!(plan.contains("worktree add -b stack/dev"), "{plan}");
    assert!(plan.contains("worktree move"), "{plan}");
    assert!(old_rig.is_dir(), "the dry run moved a worktree");
    assert!(
        !stack.thread_root("dev").exists(),
        "the dry run made a checkout"
    );

    let out = stack.pot(&["migrate"]).output().expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    let new_root = stack.thread_root("dev");
    assert!(new_root.join("pot.toml").is_file());
    let rig = stack.worktree("dev", "rig");
    let ui = stack.worktree("dev", "ui");
    assert_eq!(branch(&stack, &rig), "stack/dev", "branch names are kept");
    assert!(rig.join("work.txt").is_file(), "the commit moved");
    assert_eq!(
        std::fs::read_to_string(ui.join("scratch.txt")).expect("dirty file"),
        "wip\n",
        "uncommitted work moved"
    );
    let pot = new_root.join(".pot");
    assert_eq!(
        std::fs::read_to_string(pot.join("profile")).unwrap(),
        "chat\n"
    );
    assert!(pot.join("devenv.lock").is_file());
    assert_eq!(
        std::fs::read_to_string(pot.join(".devenv/state/analytics/db")).unwrap(),
        "rows\n"
    );
    assert!(
        !pot.join(".devenv/gc-root").exists(),
        "generated files stay behind"
    );
    assert!(!root.join("threads").exists(), "threads/ was left");
    assert!(!root.join(".pot/threads").exists(), ".pot/threads was left");

    let rows = status_rows(&stack, "dev");
    let rig_row = rows
        .iter()
        .find(|row| row["repo"] == "rig")
        .expect("rig row");
    assert_eq!(rig_row["ahead"], 1, "{rows:?}");
    assert_eq!(rig_row["branch"], "stack/dev");
}

#[test]
fn a_t3_checkout_keeps_its_thread_in_place_and_its_stray_clone_moves_home() {
    let stack = Stack::real_with_manifest(THREE_REPOS);
    let t3 = stack.real_root("t3");
    // The checkout's own `pot up` cloned cram there, because the primary
    // checkout had none.
    std::fs::create_dir_all(t3.join("repos")).expect("mkdir");
    std::fs::rename(stack.clone_dir("cram"), t3.join("repos/cram")).expect("strand cram");
    legacy(
        &stack,
        &t3,
        "dev",
        &[
            ("rig", stack.clone_dir("rig")),
            ("cram", t3.join("repos/cram")),
        ],
    );
    stack.commit(&t3.join("threads/dev/rig"), "a.txt", "a\n", "ahead");

    let out = stack
        .pot(&["migrate"])
        .current_dir(&t3)
        .output()
        .expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    assert!(
        stack.clone_dir("cram").join(".git").is_dir(),
        "cram's canonical clone is in the primary checkout"
    );
    for repo in ["rig", "cram"] {
        let path = t3.join("repos").join(repo);
        assert!(path.join(".git").is_file(), "{repo} is a linked worktree");
        assert_eq!(branch(&stack, &path), "stack/dev");
    }
    let cram_list = stack.git(
        &stack.clone_dir("cram"),
        &["worktree", "list", "--porcelain"],
    );
    assert!(
        cram_list.contains(&format!("worktree {}", t3.join("repos/cram").display())),
        "{cram_list}"
    );
    assert!(!cram_list.contains("prunable"), "{cram_list}");
    assert_eq!(
        branch(&stack, &t3),
        "stack/t3",
        "the checkout's branch stays"
    );
    assert!(!t3.join("threads").exists());
    assert_eq!(
        std::fs::read_to_string(t3.join(".pot/profile")).unwrap(),
        "chat\n"
    );

    let rows = status_rows(&stack, "t3");
    let names: Vec<&str> = rows.iter().filter_map(|row| row["repo"].as_str()).collect();
    assert_eq!(names, vec!["cram", "rig"], "{rows:?}");
    let rig_row = rows.iter().find(|row| row["repo"] == "rig").expect("rig");
    assert_eq!(rig_row["ahead"], 1);
}

#[test]
fn keep_makes_the_primary_checkout_hold_the_thread() {
    let stack = Stack::real();
    let root = stack.root().to_path_buf();
    legacy(
        &stack,
        &root,
        "dev",
        &[
            ("rig", stack.clone_dir("rig")),
            ("ui", stack.clone_dir("ui")),
        ],
    );
    stack.commit(&root.join("threads/dev/rig"), "a.txt", "a\n", "ahead");

    let out = stack
        .pot(&["migrate", "--keep", "dev"])
        .output()
        .expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    for repo in ["rig", "ui"] {
        assert_eq!(branch(&stack, &stack.clone_dir(repo)), "stack/dev");
    }
    assert!(stack.clone_dir("rig").join("a.txt").is_file());
    assert_eq!(
        std::fs::read_to_string(root.join(".pot/profile")).unwrap(),
        "chat\n"
    );
    assert!(!stack.threads_dir().exists(), "kept means no new checkout");
    assert!(!root.join("threads").exists());

    let rows = status_rows(&stack, "stack");
    assert_eq!(rows.len(), 2, "{rows:?}");
}

#[test]
fn several_threads_in_one_checkout_need_keep() {
    let stack = Stack::real();
    let t3 = stack.real_root("t3");
    for name in ["a", "b"] {
        legacy(&stack, &t3, name, &[("rig", stack.clone_dir("rig"))]);
    }
    // Two legacy threads cannot both be on stack/<name> from one clone and
    // also stay here.
    let out = stack
        .pot(&["migrate"])
        .current_dir(&t3)
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(2), "stderr:\n{}", stderr(&out));
    assert!(
        stderr(&out).contains("only one can stay there"),
        "{}",
        stderr(&out)
    );
    assert!(stderr(&out).contains("--keep"), "{}", stderr(&out));
    assert!(
        t3.join("threads/a/rig").is_dir(),
        "a refusal moved something"
    );

    let out = stack
        .pot(&["migrate", "--keep", "a"])
        .current_dir(&t3)
        .output()
        .expect("run pot");
    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    assert_eq!(branch(&stack, &t3.join("repos/rig")), "stack/a");
    assert_eq!(branch(&stack, &stack.worktree("b", "rig")), "stack/b");
}

#[test]
fn a_running_thread_is_refused_before_anything_moves() {
    let stack = Stack::real();
    let root = stack.root().to_path_buf();
    legacy(&stack, &root, "dev", &[("rig", stack.clone_dir("rig"))]);

    let out = stack
        .pot(&["migrate"])
        .env("PROCESSES_RUNNING", "1")
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "stderr:\n{}", stderr(&out));
    assert!(
        stderr(&out).contains("is still running"),
        "{}",
        stderr(&out)
    );
    assert!(root.join("threads/dev/rig").is_dir());
}

#[test]
fn a_thread_whose_devenv_does_not_answer_is_refused_before_anything_moves() {
    let stack = Stack::real();
    let root = stack.root().to_path_buf();
    legacy(&stack, &root, "dev", &[("rig", stack.clone_dir("rig"))]);
    let broken = stack.base().join("broken-devenv");
    helpers::write_program(&broken, b"#!/bin/sh\necho 'no space left' >&2\nexit 1\n");

    let out = stack
        .pot(&["migrate"])
        .env("POT_DEVENV", &broken)
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "stderr:\n{}", stderr(&out));
    assert!(
        stderr(&out).contains("cannot tell whether thread 'dev' is still running"),
        "{}",
        stderr(&out)
    );
    assert!(root.join("threads/dev/rig").is_dir());
}

#[test]
fn an_existing_target_is_refused_before_anything_moves() {
    let stack = Stack::real();
    let root = stack.root().to_path_buf();
    legacy(&stack, &root, "dev", &[("rig", stack.clone_dir("rig"))]);
    std::fs::create_dir_all(stack.thread_root("dev")).expect("in the way");

    let out = stack.pot(&["migrate"]).output().expect("run pot");

    assert_eq!(out.status.code(), Some(2), "stderr:\n{}", stderr(&out));
    assert!(stderr(&out).contains("already exists"), "{}", stderr(&out));
    assert!(root.join("threads/dev/rig").is_dir());
}

#[test]
fn nothing_to_migrate_is_not_an_error() {
    let stack = Stack::real();

    let out = stack.pot(&["migrate"]).output().expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    assert!(
        stderr(&out).contains("nothing to migrate"),
        "{}",
        stderr(&out)
    );
}
