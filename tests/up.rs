mod helpers;

use helpers::Stack;
use pot::exec::shell_join;

fn line(argv: &[String]) -> String {
    shell_join(argv)
}

#[test]
fn dry_run_prints_every_command_and_runs_nothing() {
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
    assert!(stack.calls().is_empty(), "dry run ran something");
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
        argv.push("stack/chat".to_string());
        argv.push("--base".to_string());
        argv.push("main".to_string());
    } else {
        argv.push("stack/chat".to_string());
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
}

#[test]
fn up_resumes_an_existing_branch_without_create() {
    let stack = Stack::new();
    let root = stack.root();
    let wt = stack.wt.display().to_string();
    let clone = |repo: &str| root.join("repos").join(repo).display().to_string();
    let list = stack.write(
        "branches.json",
        r#"{"branches":[{"name":"main"},{"name":"stack/chat"}]}"#,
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
