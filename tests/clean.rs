mod helpers;

use helpers::{list_payload, Changes, Stack};

/// `wt -C <clone> list --format=json`
fn list_call(wt: &str, clone: &str) -> Vec<String> {
    vec![
        wt.to_string(),
        "-C".to_string(),
        clone.to_string(),
        "list".to_string(),
        "--format=json".to_string(),
    ]
}

/// `wt -C <clone> remove <branch> --force --force-delete --yes`
fn remove_call(wt: &str, clone: &str, branch: &str) -> Vec<String> {
    vec![
        wt.to_string(),
        "-C".to_string(),
        clone.to_string(),
        "remove".to_string(),
        branch.to_string(),
        "--force".to_string(),
        "--force-delete".to_string(),
        "--foreground".to_string(),
        "--no-hooks".to_string(),
        "--yes".to_string(),
    ]
}

/// A clean `chat` thread holding `rig` and `ui`.
fn clean_thread(stack: &Stack) -> std::path::PathBuf {
    let root = stack.root();
    stack.thread("chat", &["rig", "ui"]);
    stack.list_fixtures(&[
        (
            "rig",
            list_payload(
                &root.join("repos/rig"),
                &root.join("threads/chat/rig"),
                "stack/chat",
                0,
                Changes::CLEAN,
            ),
        ),
        (
            "ui",
            list_payload(
                &root.join("repos/ui"),
                &root.join("threads/chat/ui"),
                "stack/chat",
                0,
                Changes::CLEAN,
            ),
        ),
    ])
}

#[test]
fn clean_removes_every_worktree_then_the_thread_directory() {
    let stack = Stack::new();
    let root = stack.root();
    let wt = stack.wt.display().to_string();
    let lists = clean_thread(&stack);

    let out = stack
        .pot(&["clean", "chat"])
        .env("LIST_JSON_DIR", &lists)
        .output()
        .expect("run pot");

    assert!(
        out.status.success(),
        "clean: {:?}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );

    let calls = stack.calls();
    let expected: Vec<Vec<String>> = vec![
        list_call(&wt, &root.join("repos/rig").display().to_string()),
        list_call(&wt, &root.join("repos/ui").display().to_string()),
        remove_call(
            &wt,
            &root.join("repos/rig").display().to_string(),
            "stack/chat",
        ),
        remove_call(
            &wt,
            &root.join("repos/ui").display().to_string(),
            "stack/chat",
        ),
    ];
    let actual: Vec<Vec<String>> = calls.iter().map(|call| call.argv.clone()).collect();
    assert_eq!(actual, expected);
    for call in &calls {
        assert_eq!(call.worktrunk_config, stack.config_path());
    }

    assert!(
        !root.join("threads/chat").exists(),
        "thread directory survived clean"
    );
}

#[test]
fn clean_removes_the_thread_project_directory() {
    let stack = Stack::new();
    let root = stack.root();
    let lists = clean_thread(&stack);
    stack.project("chat", "chat");

    let out = stack
        .pot(&["clean", "chat"])
        .env("LIST_JSON_DIR", &lists)
        .output()
        .expect("run pot");

    assert!(out.status.success(), "clean: {:?}", out.status);
    assert!(
        !root.join(".pot/threads/chat").exists(),
        "per-thread project survived"
    );
}

#[test]
fn clean_refuses_a_running_thread() {
    let stack = Stack::new();
    let root = stack.root();
    let lists = clean_thread(&stack);
    stack.project("chat", "chat");

    let out = stack
        .pot(&["clean", "chat"])
        .env("LIST_JSON_DIR", &lists)
        .env("PROCESSES_RUNNING", "1")
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "clean: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("is still running"), "{stderr}");
    assert!(stderr.contains("pot down chat --thread chat"), "{stderr}");
    assert!(
        stack
            .calls()
            .iter()
            .all(|call| !call.argv.iter().any(|arg| arg == "remove")),
        "clean removed a running thread: {:?}",
        stack.calls()
    );
    assert!(root.join("threads/chat/rig").is_dir(), "clean removed rig");
    assert!(
        root.join(".pot/threads/chat").is_dir(),
        "clean removed the project"
    );
}

#[test]
fn a_dirty_thread_is_refused_and_nothing_is_removed() {
    let stack = Stack::new();
    let root = stack.root();
    stack.thread("chat", &["rig", "ui"]);
    let lists = stack.list_fixtures(&[
        (
            "rig",
            list_payload(
                &root.join("repos/rig"),
                &root.join("threads/chat/rig"),
                "stack/chat",
                0,
                Changes::UNTRACKED,
            ),
        ),
        (
            "ui",
            list_payload(
                &root.join("repos/ui"),
                &root.join("threads/chat/ui"),
                "stack/chat",
                0,
                Changes::MODIFIED,
            ),
        ),
    ]);

    let out = stack
        .pot(&["clean", "chat"])
        .env("LIST_JSON_DIR", &lists)
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "clean: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("rig"), "{stderr}");
    assert!(stderr.contains("ui"), "{stderr}");

    let removed: Vec<Vec<String>> = stack
        .calls()
        .into_iter()
        .map(|call| call.argv)
        .filter(|argv| argv.iter().any(|arg| arg == "remove"))
        .collect();
    assert!(removed.is_empty(), "removed anyway: {removed:?}");
    assert!(root.join("threads/chat/rig").is_dir(), "rig was deleted");
    assert!(root.join("threads/chat/ui").is_dir(), "ui was deleted");
}

#[test]
fn force_removes_a_dirty_thread() {
    let stack = Stack::new();
    let root = stack.root();
    let wt = stack.wt.display().to_string();
    stack.thread("chat", &["rig", "ui"]);
    let lists = stack.list_fixtures(&[
        (
            "rig",
            list_payload(
                &root.join("repos/rig"),
                &root.join("threads/chat/rig"),
                "stack/chat",
                0,
                Changes::MODIFIED,
            ),
        ),
        (
            "ui",
            list_payload(
                &root.join("repos/ui"),
                &root.join("threads/chat/ui"),
                "stack/chat",
                0,
                Changes::UNTRACKED,
            ),
        ),
    ]);

    let out = stack
        .pot(&["clean", "chat", "--force"])
        .env("LIST_JSON_DIR", &lists)
        .output()
        .expect("run pot");

    assert!(
        out.status.success(),
        "clean --force: {:?}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );

    let removes: Vec<Vec<String>> = stack
        .calls()
        .into_iter()
        .map(|call| call.argv)
        .filter(|argv| argv.iter().any(|arg| arg == "remove"))
        .collect();
    let expected = vec![
        remove_call(
            &wt,
            &root.join("repos/rig").display().to_string(),
            "stack/chat",
        ),
        remove_call(
            &wt,
            &root.join("repos/ui").display().to_string(),
            "stack/chat",
        ),
    ];
    assert_eq!(removes, expected);
    assert!(
        !root.join("threads/chat").exists(),
        "thread directory survived"
    );
}

#[test]
fn dry_run_prints_the_commands_and_removes_nothing() {
    let stack = Stack::new();
    let root = stack.root();
    let wt = stack.wt.display().to_string();
    let lists = clean_thread(&stack);

    let out = stack
        .pot(&["clean", "chat", "--dry-run"])
        .env("LIST_JSON_DIR", &lists)
        .output()
        .expect("run pot");

    assert!(out.status.success(), "clean --dry-run: {:?}", out.status);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let expected = format!(
        "{}\n{}\nrm -rf {}\n",
        pot::exec::shell_join(&remove_call(
            &wt,
            &root.join("repos/rig").display().to_string(),
            "stack/chat",
        )),
        pot::exec::shell_join(&remove_call(
            &wt,
            &root.join("repos/ui").display().to_string(),
            "stack/chat",
        )),
        root.join("threads/chat").display(),
    );
    assert_eq!(stdout, expected);

    let removed: Vec<Vec<String>> = stack
        .calls()
        .into_iter()
        .map(|call| call.argv)
        .filter(|argv| argv.iter().any(|arg| arg == "remove"))
        .collect();
    assert!(removed.is_empty(), "dry run removed: {removed:?}");
    assert!(root.join("threads/chat/rig").is_dir(), "rig was deleted");
    assert!(root.join("threads/chat/ui").is_dir(), "ui was deleted");
}

#[test]
fn unknown_thread_is_a_usage_error() {
    let stack = Stack::new();

    let out = stack.pot(&["clean", "nope"]).output().expect("run pot");

    assert_eq!(out.status.code(), Some(2), "clean: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("unknown thread 'nope'"), "{stderr}");
    assert!(stack.calls().is_empty(), "clean ran wt");
}

#[test]
fn a_thread_name_that_is_a_path_is_refused() {
    let stack = Stack::new();
    let root = stack.root();
    stack.thread("chat", &["rig"]);
    std::fs::create_dir_all(root.join("escape/rig")).expect("create outside dir");

    let out = stack
        .pot(&["clean", "../escape"])
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(2), "clean: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("unknown thread '../escape'"), "{stderr}");
    assert!(stack.calls().is_empty(), "clean ran wt");
    assert!(root.join("escape/rig").is_dir(), "deleted outside threads/");
}

#[test]
fn unmerged_commits_block_clean_without_force() {
    let stack = Stack::new();
    let root = stack.root();
    stack.thread("chat", &["rig", "ui"]);
    let lists = stack.list_fixtures(&[
        (
            "rig",
            list_payload(
                &root.join("repos/rig"),
                &root.join("threads/chat/rig"),
                "stack/chat",
                0,
                Changes::CLEAN,
            ),
        ),
        (
            "ui",
            list_payload(
                &root.join("repos/ui"),
                &root.join("threads/chat/ui"),
                "stack/chat",
                2,
                Changes::CLEAN,
            ),
        ),
    ]);

    let out = stack
        .pot(&["clean", "chat"])
        .env("LIST_JSON_DIR", &lists)
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "clean: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("commits not on the default branch: ui"),
        "{stderr}"
    );
    assert!(root.join("threads/chat/ui").is_dir(), "clean removed ui");
    assert!(
        stack
            .calls()
            .iter()
            .all(|call| !call.argv.iter().any(|arg| arg == "remove")),
        "clean ran remove despite unmerged commits: {:?}",
        stack.calls()
    );
}

#[test]
fn force_removes_a_thread_with_unmerged_commits() {
    let stack = Stack::new();
    let root = stack.root();
    stack.thread("chat", &["rig"]);
    let lists = stack.list_fixtures(&[(
        "rig",
        list_payload(
            &root.join("repos/rig"),
            &root.join("threads/chat/rig"),
            "stack/chat",
            2,
            Changes::CLEAN,
        ),
    )]);

    let out = stack
        .pot(&["clean", "chat", "--force"])
        .env("LIST_JSON_DIR", &lists)
        .output()
        .expect("run pot");

    assert!(out.status.success(), "clean: {:?}", out.status);
    assert!(!root.join("threads/chat").exists(), "thread survived");
}

#[test]
fn a_directory_with_no_worktree_row_blocks_clean() {
    let stack = Stack::new();
    let root = stack.root();
    let lists = clean_thread(&stack);
    let stray = root.join("threads/chat/old-repo");
    std::fs::create_dir_all(&stray).expect("stray dir");
    std::fs::write(stray.join("notes.txt"), "untracked").expect("stray file");

    let out = stack
        .pot(&["clean", "chat"])
        .env("LIST_JSON_DIR", &lists)
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "clean: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("old-repo"), "{stderr}");
    let removed: Vec<Vec<String>> = stack
        .calls()
        .into_iter()
        .map(|call| call.argv)
        .filter(|argv| argv.iter().any(|arg| arg == "remove"))
        .collect();
    assert!(removed.is_empty(), "removed anyway: {removed:?}");
    assert!(stray.join("notes.txt").is_file(), "stray dir was deleted");
    assert!(root.join("threads/chat/rig").is_dir(), "rig was deleted");

    let out = stack
        .pot(&["clean", "chat", "--force"])
        .env("LIST_JSON_DIR", &lists)
        .output()
        .expect("run pot");

    assert!(
        out.status.success(),
        "clean --force: {:?}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!root.join("threads/chat").exists(), "thread survived clean");
}

#[cfg(unix)]
#[test]
fn clean_through_a_symlinked_root_still_refuses_a_dirty_thread() {
    let stack = Stack::new();
    let root = stack.root();
    let link = root.join("link");
    std::os::unix::fs::symlink(root, &link).expect("symlink");
    stack.thread("chat", &["rig"]);
    let lists = stack.list_fixtures(&[(
        "rig",
        list_payload(
            &root.join("repos/rig"),
            &root.join("threads/chat/rig"),
            "stack/chat",
            0,
            Changes::MODIFIED,
        ),
    )]);

    let out = stack
        .pot(&["clean", "chat"])
        .env("POT_ROOT", &link)
        .env("LIST_JSON_DIR", &lists)
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "clean: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("rig"), "{stderr}");
    assert!(
        root.join("threads/chat/rig").is_dir(),
        "dirty worktree was deleted"
    );
}
