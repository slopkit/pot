mod helpers;

use helpers::Stack;
use pot::exec::shell_join;

fn line(argv: &[String]) -> String {
    shell_join(argv)
}

#[test]
fn dry_run_prints_every_command_and_runs_only_read_only_lists() {
    let stack = Stack::new();
    let root = stack.root();
    let wt = stack.wt.display().to_string();
    let devenv = stack.devenv.display().to_string();
    let clone = |repo: &str| root.join("repos").join(repo).display().to_string();
    let wt_path = |repo: &str| root.join("threads/chat").join(repo).display().to_string();

    let out = stack
        .pot(&["up", "chat", "--dry-run"])
        .output()
        .expect("run pot");

    assert!(out.status.success(), "status: {:?}", out.status);
    let stdout = String::from_utf8_lossy(&out.stdout);

    let thread_dir = root.join("threads/chat").display().to_string();
    let mut expected = Vec::new();
    for repo in ["rig", "ui"] {
        expected.push(line(&list_call(&wt, &clone(repo))));
        expected.push(line(&switch_call(&wt, &clone(repo), &thread_dir, true)));
    }
    expected.push(line(&[
        devenv.clone(),
        "-o".into(),
        "rig".into(),
        format!("path:{}", wt_path("rig")),
        "-o".into(),
        "ui".into(),
        format!("path:{}", wt_path("ui")),
        "up".into(),
    ]));

    let printed: Vec<&str> = stdout.lines().collect();
    assert_eq!(printed, expected, "stdout:\n{stdout}");

    let calls = stack.calls();
    let lists: Vec<Vec<String>> = calls.iter().map(|call| call.argv.clone()).collect();
    assert_eq!(
        lists,
        vec![list_call(&wt, &clone("rig")), list_call(&wt, &clone("ui"))],
        "dry run ran something other than the branch check"
    );
    for call in &calls {
        assert_eq!(call.worktrunk_config, stack.config_path());
    }
}

#[test]
fn dry_run_prints_the_resume_form_when_the_branch_exists() {
    let stack = Stack::new();
    let root = stack.root();
    let wt = stack.wt.display().to_string();
    let list = stack.write(
        "branches.json",
        r#"{"items":[{"branch":"main"},{"branch":"stack/chat"}]}"#,
    );

    let out = stack
        .pot(&["up", "chat", "--dry-run"])
        .env("LIST_JSON", &list)
        .output()
        .expect("run pot");

    assert!(out.status.success(), "status: {:?}", out.status);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let thread_dir = root.join("threads/chat").display().to_string();
    let switch_lines: Vec<&str> = stdout
        .lines()
        .filter(|line| line.contains(" switch "))
        .collect();
    let expected: Vec<String> = ["rig", "ui"]
        .iter()
        .map(|repo| {
            line(&switch_call(
                &wt,
                &root.join("repos").join(repo).display().to_string(),
                &thread_dir,
                false,
            ))
        })
        .collect();
    assert_eq!(switch_lines, expected, "stdout:\n{stdout}");
}

#[test]
fn a_commit_subject_named_like_the_branch_is_not_a_branch() {
    let stack = Stack::new();
    let list = stack.write(
        "branches.json",
        r#"{"items":[{"branch":"main","head":{"subject":"stack/chat"}}]}"#,
    );

    let out = stack
        .pot(&["up", "chat", "--dry-run"])
        .env("LIST_JSON", &list)
        .output()
        .expect("run pot");

    assert!(out.status.success(), "status: {:?}", out.status);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("--create"), "stdout:\n{stdout}");
}

#[test]
fn malformed_list_json_stops_before_any_switch() {
    let stack = Stack::new();
    let list = stack.write("branches.json", "{not json");

    let out = stack
        .pot(&["up", "chat"])
        .env("LIST_JSON", &list)
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "status: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("cannot parse"), "{stderr}");
    assert!(
        stack
            .calls()
            .iter()
            .all(|call| !call.argv.iter().any(|arg| arg == "switch")),
        "switched with an unreadable list: {:?}",
        stack.calls()
    );
}

/// `wt -C <clone> list --format=json --branches`
fn list_call(wt: &str, clone: &str) -> Vec<String> {
    vec![
        wt.to_string(),
        "-C".to_string(),
        clone.to_string(),
        "list".to_string(),
        "--format=json".to_string(),
        "--branches".to_string(),
    ]
}

/// `wt -C <clone> --config-set … switch …`
fn switch_call(wt: &str, clone: &str, worktree_dir: &str, create: bool) -> Vec<String> {
    switch_call_with(wt, clone, worktree_dir, "stack/chat", "main", create)
}

/// `wt -C <clone> --config-set … switch …` with an explicit branch and base.
fn switch_call_with(
    wt: &str,
    clone: &str,
    worktree_dir: &str,
    branch: &str,
    base: &str,
    create: bool,
) -> Vec<String> {
    let mut argv = vec![
        wt.to_string(),
        "-C".to_string(),
        clone.to_string(),
        "--config-set".to_string(),
        format!("worktree-path = \"{worktree_dir}/{{{{ repo }}}}\""),
        "switch".to_string(),
    ];
    if create {
        argv.push("--create".to_string());
        argv.push(branch.to_string());
        argv.push("--base".to_string());
        argv.push(base.to_string());
    } else {
        argv.push(branch.to_string());
    }
    for flag in ["--no-cd", "--no-hooks", "--yes", "--format=json"] {
        argv.push(flag.to_string());
    }
    argv
}

#[test]
fn up_materializes_each_repo_then_execs_devenv() {
    let stack = Stack::new();
    let root = stack.root();
    let wt = stack.wt.display().to_string();
    let devenv = stack.devenv.display().to_string();
    let clone = |repo: &str| root.join("repos").join(repo).display().to_string();
    let wt_path = |repo: &str| root.join("threads/chat").join(repo).display().to_string();

    let out = stack.pot(&["up", "chat"]).output().expect("run pot");
    assert!(out.status.success(), "status: {:?}", out.status);
    let stdout = String::from_utf8_lossy(&out.stdout);

    let calls = stack.calls();
    let thread_dir = root.join("threads/chat").display().to_string();
    let expected: Vec<Vec<String>> = vec![
        list_call(&wt, &clone("rig")),
        switch_call(&wt, &clone("rig"), &thread_dir, true),
        list_call(&wt, &clone("ui")),
        switch_call(&wt, &clone("ui"), &thread_dir, true),
        vec![
            devenv.clone(),
            "-o".to_string(),
            "rig".to_string(),
            format!("path:{}", wt_path("rig")),
            "-o".to_string(),
            "ui".to_string(),
            format!("path:{}", wt_path("ui")),
            "up".to_string(),
        ],
    ];
    let actual: Vec<Vec<String>> = calls.iter().map(|call| call.argv.clone()).collect();
    assert_eq!(actual, expected);

    for call in &calls[..4] {
        assert_eq!(call.worktrunk_config, stack.config_path());
    }
    assert_eq!(calls[4].worktrunk_config, "", "devenv got the wt config");

    assert!(
        stdout.contains(&format!("rig -> {}", wt_path("rig"))),
        "{stdout}"
    );
    assert!(
        stdout.contains(&format!("ui -> {}", wt_path("ui"))),
        "{stdout}"
    );

    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("pot: [1/4] thread \"chat\""), "{stderr}");
    assert!(stderr.contains("pot: [2/4] repo rig"), "{stderr}");
    assert!(
        stderr.contains("pot: repo rig: checking whether"),
        "{stderr}"
    );
    assert!(stderr.contains("pot:   $ "), "{stderr}");
}

#[test]
fn quiet_suppresses_progress_but_keeps_the_dry_run_plan() {
    let stack = Stack::new();

    let out = stack
        .pot(&["up", "chat", "--dry-run"])
        .env("POT_QUIET", "1")
        .output()
        .expect("run pot");
    assert!(out.status.success(), "status: {:?}", out.status);

    assert!(
        !String::from_utf8_lossy(&out.stderr).contains("pot:"),
        "quiet mode printed progress: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!out.stdout.is_empty(), "quiet hid the dry-run plan");
}

#[test]
fn up_resumes_an_existing_branch_without_create() {
    let stack = Stack::new();
    let root = stack.root();
    let wt = stack.wt.display().to_string();
    let clone = |repo: &str| root.join("repos").join(repo).display().to_string();
    let list = stack.write(
        "branches.json",
        r#"{"items":[{"branch":"main"},{"branch":"stack/chat"}]}"#,
    );

    let out = stack
        .pot(&["up", "chat"])
        .env("LIST_JSON", &list)
        .output()
        .expect("run pot");
    assert!(out.status.success(), "status: {:?}", out.status);

    let calls = stack.calls();
    let switches: Vec<&Vec<String>> = calls
        .iter()
        .map(|call| &call.argv)
        .filter(|argv| argv.iter().any(|arg| arg == "switch"))
        .collect();
    assert_eq!(switches.len(), 2, "calls: {calls:?}");

    let thread_dir = root.join("threads/chat").display().to_string();
    let expected = vec![
        switch_call(&wt, &clone("rig"), &thread_dir, false),
        switch_call(&wt, &clone("ui"), &thread_dir, false),
    ];
    let actual: Vec<Vec<String>> = switches.into_iter().cloned().collect();
    assert_eq!(actual, expected);
}

#[test]
fn failed_switch_reports_what_was_materialized_and_exits_1() {
    let stack = Stack::new();
    let root = stack.root();
    let rig_path = root.join("threads/chat/rig");
    let ui_path = root.join("threads/chat/ui");
    let fixture = stack.write(
        "switch.json",
        &format!(r#"{{"worktree":{{"path":"{}"}}}}"#, ui_path.display()),
    );

    let out = stack
        .pot(&["up", "chat"])
        .env("SWITCH_FAIL_REPO", "repos/ui")
        .env("SWITCH_JSON", &fixture)
        .env("SWITCH_EXIT", "1")
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "status: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains(&format!("materialized rig -> {}", rig_path.display())),
        "{stderr}"
    );
    assert!(
        stderr.contains(&format!("materialized ui -> {}", ui_path.display())),
        "{stderr}"
    );
    assert!(stderr.contains("switch exploded"), "{stderr}");

    let calls = stack.calls();
    assert_eq!(calls.len(), 4, "calls: {calls:?}");
    assert!(
        calls
            .iter()
            .all(|call| !call.argv.iter().any(|arg| arg == "up")),
        "devenv ran after a failed switch"
    );
}

#[test]
fn down_runs_devenv_down_in_the_profile_dir_and_keeps_worktrees() {
    let stack = Stack::new();
    let root = stack.root();
    let devenv = stack.devenv.display().to_string();

    let out = stack.pot(&["down", "chat"]).output().expect("run pot");
    assert!(out.status.success(), "status: {:?}", out.status);

    let calls = stack.calls();
    let expected: Vec<Vec<String>> = vec![vec![devenv, "down".to_string()]];
    let actual: Vec<Vec<String>> = calls.iter().map(|call| call.argv.clone()).collect();
    assert_eq!(actual, expected);
    assert_eq!(
        calls[0].cwd,
        root.join("profiles/chat").display().to_string()
    );
    assert_eq!(calls[0].worktrunk_config, "", "devenv got the wt config");
}

#[test]
fn branch_and_base_flags_reach_the_switch_argv() {
    let stack = Stack::new();
    let root = stack.root();
    let wt = stack.wt.display().to_string();
    let clone = |repo: &str| root.join("repos").join(repo).display().to_string();

    let out = stack
        .pot(&["up", "chat", "--branch", "feat/x", "--base", "release/1"])
        .output()
        .expect("run pot");
    assert!(out.status.success(), "status: {:?}", out.status);

    let thread_dir = root.join("threads/chat").display().to_string();
    let expected: Vec<Vec<String>> = vec![
        list_call(&wt, &clone("rig")),
        switch_call_with(&wt, &clone("rig"), &thread_dir, "feat/x", "release/1", true),
        list_call(&wt, &clone("ui")),
        switch_call_with(&wt, &clone("ui"), &thread_dir, "feat/x", "release/1", true),
    ];
    let actual: Vec<Vec<String>> = stack
        .calls()
        .into_iter()
        .map(|call| call.argv)
        .filter(|argv| argv.iter().any(|arg| arg == "switch" || arg == "list"))
        .collect();
    assert_eq!(actual, expected);
}

#[test]
fn a_failing_first_switch_reports_materialized_none() {
    let stack = Stack::new();

    let out = stack
        .pot(&["up", "chat"])
        .env("SWITCH_FAIL_REPO", "repos/rig")
        .env("SWITCH_EXIT", "1")
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "status: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("materialized: none"), "{stderr}");
    assert!(stderr.contains("switch exploded"), "{stderr}");
}

#[test]
fn a_missing_wt_after_the_first_switch_reports_what_was_materialized() {
    let stack = Stack::new();
    let root = stack.root();
    let wt = stack.vanishing_wt();

    let out = stack
        .pot(&["up", "chat"])
        .env("POT_WT", &wt)
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "status: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains(&format!(
            "materialized rig -> {}",
            root.join("threads/chat/rig").display()
        )),
        "{stderr}"
    );
    assert!(!stderr.contains("materialized ui"), "{stderr}");
    assert!(
        stack
            .calls()
            .iter()
            .all(|call| !call.argv.iter().any(|arg| arg == "up")),
        "devenv ran after a missing wt"
    );
}

#[test]
fn down_exits_1_when_the_child_fails() {
    let stack = Stack::new();

    let out = stack
        .pot(&["down", "chat"])
        .env("FIXTURE_EXIT", "1")
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "status: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("devenv"), "{stderr}");
}

#[test]
fn a_missing_devenv_fails_before_any_worktree_is_created() {
    let stack = Stack::new();

    let out = stack
        .pot(&["up", "chat"])
        .env("POT_DEVENV", stack.root().join("no-devenv"))
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "status: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("devenv"), "{stderr}");
    assert!(stderr.contains("POT_DEVENV"), "{stderr}");
    assert!(
        stack.calls().is_empty(),
        "up touched worktrees without devenv: {:?}",
        stack.calls()
    );
}

#[test]
fn a_traversal_thread_name_is_a_usage_error() {
    let stack = Stack::new();

    let out = stack
        .pot(&["up", "chat", "--thread", "../evil"])
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(2), "status: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("invalid thread '../evil'"), "{stderr}");
    assert!(stack.calls().is_empty(), "up ran a subprocess");
}

#[test]
fn a_thread_name_with_a_quote_is_a_usage_error() {
    let stack = Stack::new();

    let out = stack
        .pot(&["up", "chat", "--thread", "bad\"name"])
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(2), "status: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("invalid thread 'bad\"name'"), "{stderr}");
    assert!(stack.calls().is_empty(), "up ran a subprocess");
}
