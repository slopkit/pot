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
fn up_clones_a_missing_repo_before_touching_worktrees() {
    let stack = Stack::new();
    let git = stack.git.display().to_string();
    stack.remove_clone("rig");
    let url = "git@example.com:rig.git";
    let clone = stack.root().join("repos/rig");

    let out = stack.pot(&["up", "chat"]).output().expect("run pot");
    assert!(
        out.status.success(),
        "up: {:?}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );

    let argv: Vec<Vec<String>> = stack.calls().into_iter().map(|call| call.argv).collect();
    assert_eq!(
        argv.first(),
        Some(&clone_call(&git, url, &clone)),
        "clone did not run first: {argv:?}"
    );
    assert!(
        argv.iter()
            .any(|call| call.iter().any(|arg| arg == "switch")),
        "up did not switch after cloning: {argv:?}"
    );
}

#[test]
fn up_dry_run_prints_the_clone_and_a_create_switch_without_asking_wt() {
    let stack = Stack::new();
    let root = stack.root();
    let git = stack.git.display().to_string();
    let wt = stack.wt.display().to_string();
    let url = "git@example.com:ui.git";
    stack.remove_clone("ui");

    let out = stack
        .pot(&["up", "chat", "--dry-run"])
        .output()
        .expect("run pot");
    assert!(out.status.success(), "status: {:?}", out.status);

    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains(&pot::exec::shell_join(&clone_call(
            &git,
            url,
            &root.join("repos/ui")
        ))),
        "{stdout}"
    );

    // The missing clone cannot know the branch, so the create form is printed
    // without a `wt list` call for it.
    let thread_dir = root.join("threads/chat").display().to_string();
    let switch = pot::argv::switch_argv(
        &wt,
        root,
        &pot::plan::Worktree {
            repo: "ui".to_string(),
            clone: root.join("repos/ui"),
            path: root.join("threads/chat/ui"),
            base: "main".to_string(),
        },
        "stack/chat",
        "main",
        true,
    );
    assert!(
        stdout.contains(&pot::exec::shell_join(&switch)),
        "missing create switch in:\n{stdout}"
    );
    let _ = thread_dir;

    let lists: Vec<Vec<String>> = stack
        .calls()
        .into_iter()
        .map(|call| call.argv)
        .filter(|argv| argv.iter().any(|arg| arg == "list"))
        .collect();
    assert_eq!(lists.len(), 1, "only the present repo should be listed");
    assert!(!root.join("repos/ui").exists(), "dry run created the clone");
}
