mod helpers;

use helpers::Stack;

fn stdout(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn new_makes_a_checkout_of_the_stack_beside_it() {
    let stack = Stack::real();

    let out = stack.pot(&["new", "t1"]).output().expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    let root = std::fs::canonicalize(stack.thread_root("t1")).expect("checkout");
    assert_eq!(stdout(&out).trim(), root.display().to_string());
    assert!(root.join("pot.toml").is_file());
    assert!(root.join("profiles/chat/devenv.nix").is_file());
    assert_eq!(
        stack.git(&root, &["rev-parse", "--abbrev-ref", "HEAD"]),
        "stack/t1"
    );
    assert!(!root.join("repos").exists(), "no profile, no repos");
    assert!(stack.calls().is_empty(), "new started devenv");
}

#[test]
fn new_with_a_profile_creates_the_repo_worktrees_without_devenv() {
    let stack = Stack::real();

    let out = stack
        .pot(&["new", "t1", "--profile", "chat"])
        .output()
        .expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    for repo in ["rig", "ui"] {
        let path = stack.worktree("t1", repo);
        assert!(path.join("README").is_file(), "{}", path.display());
        assert_eq!(
            stack.git(&path, &["rev-parse", "--abbrev-ref", "HEAD"]),
            "stack/t1"
        );
    }
    assert!(stack.calls().is_empty(), "new started devenv");
    assert_eq!(
        std::fs::read_to_string(stack.thread_root("t1").join(".pot/profile")).expect("marker"),
        "chat\n"
    );
}

#[test]
fn new_dry_run_prints_the_commands_and_creates_nothing() {
    let stack = Stack::real();

    let out = stack
        .pot(&["new", "t1", "--profile", "chat", "--dry-run"])
        .output()
        .expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    let lines: Vec<String> = stdout(&out).lines().map(str::to_string).collect();
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert!(lines[0].contains("worktree add -b stack/t1"), "{lines:?}");
    assert!(lines[1].contains("repos/rig"), "{lines:?}");
    assert!(!stack.thread_root("t1").exists());
}

#[test]
fn new_refuses_a_name_that_is_taken() {
    let stack = Stack::real();
    stack.real_root("t1");

    let out = stack.pot(&["new", "t1"]).output().expect("run pot");

    assert_eq!(out.status.code(), Some(2), "stderr:\n{}", stderr(&out));
    assert!(
        stderr(&out).contains("thread 't1' already exists"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn new_needs_the_stack_root_to_be_a_git_repo() {
    let stack = Stack::new();

    let out = stack.pot(&["new", "t1"]).output().expect("run pot");

    assert_eq!(out.status.code(), Some(2), "stderr:\n{}", stderr(&out));
    assert!(
        stderr(&out).contains("is not a git repository"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn a_threads_dir_inside_the_stack_is_refused() {
    let stack = Stack::real_with_manifest(
        r#"
[stack]
default_branch = "main"
threads_dir = "work"

[repos.rig]
url = "git@example.com:rig.git"

[profiles.chat]
repos = ["rig"]
"#,
    );

    let out = stack.pot(&["new", "t1"]).output().expect("run pot");

    assert_eq!(out.status.code(), Some(2), "stderr:\n{}", stderr(&out));
    assert!(
        stderr(&out).contains("is inside the primary checkout"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn a_configured_threads_dir_holds_new_checkouts() {
    let stack = Stack::real_with_manifest(
        r#"
[stack]
default_branch = "main"
threads_dir = "../elsewhere"

[repos.rig]
url = "git@example.com:rig.git"

[profiles.chat]
repos = ["rig"]
"#,
    );

    let out = stack.pot(&["new", "t1"]).output().expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    assert!(stack.base().join("elsewhere/t1/pot.toml").is_file());
}
