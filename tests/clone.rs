mod helpers;

use helpers::Stack;

fn clone_call(git: &str, url: &str, path: &std::path::Path) -> Vec<String> {
    vec![
        git.to_string(),
        "clone".to_string(),
        url.to_string(),
        path.display().to_string(),
    ]
}

#[test]
fn clone_argv_is_a_plain_git_clone() {
    let argv = pot::clone::clone_argv(
        "git",
        "https://example.com/rig.git",
        std::path::Path::new("/r/repos/rig"),
    );
    assert_eq!(
        argv,
        vec![
            "git",
            "clone",
            "https://example.com/rig.git",
            "/r/repos/rig"
        ]
    );
}

#[test]
fn clone_creates_every_missing_repo_and_leaves_existing_ones_alone() {
    let stack = Stack::new();
    let root = stack.root();
    let git = stack.git.display().to_string();
    stack.remove_clone("ui");

    let out = stack.pot(&["clone", "chat"]).output().expect("run pot");
    assert!(
        out.status.success(),
        "clone: {:?}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );

    let calls: Vec<Vec<String>> = stack.calls().into_iter().map(|call| call.argv).collect();
    assert_eq!(
        calls,
        vec![clone_call(
            &git,
            "git@example.com:ui.git",
            &root.join("repos/ui")
        )]
    );
    assert!(
        root.join("repos/ui/.git").is_dir(),
        "the fake clone did not create a checkout"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("cloning git@example.com:ui.git"),
        "{stderr}"
    );
    assert!(stderr.contains("1 cloned, 1 already present"), "{stderr}");
}

#[test]
fn clone_dry_run_prints_the_command_and_creates_nothing() {
    let stack = Stack::new();
    let root = stack.root();
    let git = stack.git.display().to_string();
    stack.remove_clone("ui");

    let out = stack
        .pot(&["clone", "chat", "--dry-run"])
        .output()
        .expect("run pot");
    assert!(out.status.success(), "status: {:?}", out.status);

    let expected = pot::exec::shell_join(&clone_call(
        &git,
        "git@example.com:ui.git",
        &root.join("repos/ui"),
    ));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        format!("{expected}\n")
    );
    assert!(!root.join("repos/ui").exists(), "dry run cloned the repo");
    assert!(stack.calls().is_empty(), "dry run ran git");
}

#[test]
fn up_clones_a_missing_repo_from_its_url_then_creates_the_worktree() {
    let origin_root = tempfile::tempdir().expect("tempdir");
    let origin = origin_root.path().join("rig.git");
    let manifest = format!(
        r#"
[stack]
default_branch = "main"

[repos.rig]
url = "{}"

[profiles.chat]
repos = ["rig"]
"#,
        origin.display()
    );
    let stack = Stack::real_with_manifest(&manifest);
    stack.git(
        stack.root(),
        &[
            "clone",
            "-q",
            "--bare",
            &stack.clone_dir("rig").display().to_string(),
            &origin.display().to_string(),
        ],
    );
    stack.remove_clone("rig");

    let out = stack
        .pot(&["up", "chat", "--thread", "chat"])
        .output()
        .expect("run pot");

    assert!(
        out.status.success(),
        "up: {:?}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        stack.clone_dir("rig").join(".git").is_dir(),
        "no canonical clone"
    );
    let worktree = stack.worktree("chat", "rig");
    assert!(
        worktree.join("README").is_file(),
        "no worktree after cloning"
    );
    assert_eq!(
        stack.git(&worktree, &["rev-parse", "--abbrev-ref", "HEAD"]),
        "stack/chat"
    );
}
