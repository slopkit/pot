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

    let mut expected = Vec::new();
    for repo in ["rig", "ui"] {
        expected.push(line(&list_call(&wt, &clone(repo))));
        expected.push(line(&switch_call(&wt, &clone(repo), &wt_path(repo), true)));
    }
    expected.push(line(&[
        devenv.clone(),
        "--from".into(),
        format!("path:{}", root.join("profiles/chat").display()),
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
        r#"{"schema":2,"items":[{"branch":"main"},{"branch":"stack/chat"}]}"#,
    );

    let out = stack
        .pot(&["up", "chat", "--dry-run"])
        .env("LIST_JSON", &list)
        .output()
        .expect("run pot");

    assert!(out.status.success(), "status: {:?}", out.status);
    let stdout = String::from_utf8_lossy(&out.stdout);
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
                &root.join("threads/chat").join(repo).display().to_string(),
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
        r#"{"schema":2,"items":[{"branch":"main","head":{"subject":"stack/chat"}}]}"#,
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

#[test]
fn a_schema_1_list_stops_before_any_switch_and_names_the_fix() {
    let stack = Stack::new();
    let list = stack.write(
        "branches.json",
        r#"[{"branch":"main"},{"branch":"stack/chat"}]"#,
    );

    let out = stack
        .pot(&["up", "chat"])
        .env("LIST_JSON", &list)
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "status: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("JSON schema 1"), "{stderr}");
    assert!(stderr.contains("json-schema = 1"), "{stderr}");
    assert!(
        stack
            .calls()
            .iter()
            .all(|call| !call.argv.iter().any(|arg| arg == "switch")),
        "switched with schema 1: {:?}",
        stack.calls()
    );
}

#[test]
fn a_newer_list_schema_stops_before_any_switch_with_an_upgrade_hint() {
    let stack = Stack::new();
    let list = stack.write("branches.json", r#"{"schema":3,"items":[]}"#);

    let out = stack
        .pot(&["up", "chat"])
        .env("LIST_JSON", &list)
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "status: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("JSON schema 3"), "{stderr}");
    assert!(stderr.contains("upgrade pot"), "{stderr}");
    assert!(
        stack
            .calls()
            .iter()
            .all(|call| !call.argv.iter().any(|arg| arg == "switch")),
        "switched with schema 3: {:?}",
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
fn switch_call(wt: &str, clone: &str, worktree_path: &str, create: bool) -> Vec<String> {
    switch_call_with(wt, clone, worktree_path, "stack/chat", "main", create)
}

/// `wt -C <clone> --config-set … switch …` with an explicit branch and base.
fn switch_call_with(
    wt: &str,
    clone: &str,
    worktree_path: &str,
    branch: &str,
    base: &str,
    create: bool,
) -> Vec<String> {
    let mut argv = vec![
        wt.to_string(),
        "-C".to_string(),
        clone.to_string(),
        "--config-set".to_string(),
        format!("worktree-path = \"{worktree_path}\""),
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
    let expected: Vec<Vec<String>> = vec![
        list_call(&wt, &clone("rig")),
        switch_call(&wt, &clone("rig"), &wt_path("rig"), true),
        list_call(&wt, &clone("ui")),
        switch_call(&wt, &clone("ui"), &wt_path("ui"), true),
        vec![
            devenv.clone(),
            "--from".to_string(),
            format!("path:{}", root.join("profiles/chat").display()),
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

    let marker = root.join(".pot/threads/chat/profile");
    assert!(marker.is_file(), "up wrote no profile marker");
    assert_eq!(
        std::fs::read_to_string(&marker).expect("read marker"),
        "chat\n"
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
        r#"{"schema":2,"items":[{"branch":"main"},{"branch":"stack/chat"}]}"#,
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

    let expected = vec![
        switch_call(
            &wt,
            &clone("rig"),
            &root.join("threads/chat/rig").display().to_string(),
            false,
        ),
        switch_call(
            &wt,
            &clone("ui"),
            &root.join("threads/chat/ui").display().to_string(),
            false,
        ),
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
        &format!(
            r#"{{"action":"created","branch":"stack/chat","path":"{}","created_branch":true}}"#,
            ui_path.display()
        ),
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
fn down_runs_devenv_down_in_the_thread_project_and_keeps_worktrees() {
    let stack = Stack::new();
    let root = stack.root();
    let devenv = stack.devenv.display().to_string();
    stack.project("chat", "chat");

    let out = stack.pot(&["down", "chat"]).output().expect("run pot");
    assert!(out.status.success(), "status: {:?}", out.status);

    let calls = stack.calls();
    let expected: Vec<Vec<String>> = vec![vec![
        devenv,
        "--from".to_string(),
        format!("path:{}", root.join("profiles/chat").display()),
        "down".to_string(),
    ]];
    let actual: Vec<Vec<String>> = calls.iter().map(|call| call.argv.clone()).collect();
    assert_eq!(actual, expected);
    assert_eq!(
        calls[0].cwd,
        root.join(".pot/threads/chat").display().to_string()
    );
    assert_eq!(calls[0].worktrunk_config, "", "devenv got the wt config");
}

#[test]
fn down_from_a_worktree_stops_that_thread() {
    let stack = Stack::new();
    let root = stack.root();
    let devenv = stack.devenv.display().to_string();
    stack.thread("t1", &["web"]);
    stack.project("t1", "chat");

    let out = stack
        .pot(&["down", "chat"])
        .current_dir(root.join("threads/t1/web"))
        .output()
        .expect("run pot");

    assert!(out.status.success(), "status: {:?}", out.status);
    let calls = stack.calls();
    assert_eq!(
        calls[0].argv,
        vec![
            devenv,
            "--from".to_string(),
            format!("path:{}", root.join("profiles/chat").display()),
            "down".to_string(),
        ]
    );
    assert_eq!(
        calls[0].cwd,
        root.join(".pot/threads/t1").display().to_string()
    );
}

#[test]
fn down_refuses_a_thread_with_no_project() {
    let stack = Stack::new();

    let out = stack.pot(&["down", "chat"]).output().expect("run pot");
    assert_eq!(out.status.code(), Some(1), "status: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("no devenv project"), "{stderr}");
    assert!(stderr.contains("pot up chat"), "{stderr}");
    assert!(stack.calls().is_empty(), "down ran devenv anyway");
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

    let expected: Vec<Vec<String>> = vec![
        list_call(&wt, &clone("rig")),
        switch_call_with(
            &wt,
            &clone("rig"),
            &root.join("threads/chat/rig").display().to_string(),
            "feat/x",
            "release/1",
            true,
        ),
        list_call(&wt, &clone("ui")),
        switch_call_with(
            &wt,
            &clone("ui"),
            &root.join("threads/chat/ui").display().to_string(),
            "feat/x",
            "release/1",
            true,
        ),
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

const ONE_REPO: &str = r#"
[stack]
default_branch = "main"

[repos.rig]
url = "git@example.com:rig.git"

[profiles.chat]
repos = ["rig"]
"#;

#[test]
fn a_real_switch_report_verifies_the_worktree_path() {
    let stack = Stack::with_manifest(ONE_REPO);
    let path = stack.root().join("threads/chat/rig");
    let fixture = stack.write(
        "switch-ok.json",
        &format!(
            r#"{{"action":"created","branch":"stack/chat","path":"{}","created_branch":true}}"#,
            path.display()
        ),
    );

    let out = stack
        .pot(&["up", "chat"])
        .env("SWITCH_OK_JSON", &fixture)
        .output()
        .expect("run pot");

    assert!(out.status.success(), "status: {:?}", out.status);
    assert!(
        String::from_utf8_lossy(&out.stdout).contains(&format!("rig -> {}", path.display())),
        "{:?}",
        String::from_utf8_lossy(&out.stdout)
    );
}

#[test]
fn a_switch_report_at_the_wrong_path_stops_the_run() {
    let stack = Stack::with_manifest(ONE_REPO);
    let elsewhere = stack.root().join("threads/other/rig");
    let fixture = stack.write(
        "switch-wrong.json",
        &format!(
            r#"{{"action":"created","branch":"stack/chat","path":"{}","created_branch":true}}"#,
            elsewhere.display()
        ),
    );

    let out = stack
        .pot(&["up", "chat"])
        .env("SWITCH_OK_JSON", &fixture)
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "status: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("worktrunk put the worktree at"), "{stderr}");
    assert!(
        stderr.contains(&elsewhere.display().to_string()),
        "{stderr}"
    );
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
    stack.project("chat", "chat");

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
fn a_missing_profile_dir_fails_before_any_worktree_is_created() {
    let stack = Stack::new();
    let root = stack.root();
    std::fs::remove_dir_all(root.join("profiles/chat")).expect("remove profile");

    let out = stack.pot(&["up", "chat"]).output().expect("run pot");

    assert_eq!(out.status.code(), Some(2), "status: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("directory is missing"), "{stderr}");
    assert!(stderr.contains("pot doctor"), "{stderr}");
    assert!(!root.join("threads/chat").exists(), "up wrote worktrees");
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

const SEED_MANIFEST: &str = r#"
[stack]
default_branch = "main"

[repos.rig]
url = "git@example.com:rig.git"

[repos.ui]
url = "git@example.com:ui.git"

[profiles.chat]
repos = ["rig", "ui"]
devenv_dir = "profiles/chat"
copy_ignored_from = "cache"
"#;

/// One `wt list` fixture per repo. With `with_path`, each lists the seed
/// thread's worktree so pot can read its branch.
fn seed_fixtures(stack: &Stack, with_path: bool) -> std::path::PathBuf {
    let fixtures: Vec<(&str, String)> = ["rig", "ui"]
        .iter()
        .map(|repo| {
            let item = if with_path {
                let path = stack
                    .root()
                    .join("threads/cache")
                    .join(repo)
                    .display()
                    .to_string();
                format!(r#"{{"branch":"stack/cache","path":"{path}"}}"#)
            } else {
                r#"{"branch":"stack/cache"}"#.to_string()
            };
            (
                *repo,
                format!(
                    r#"{{"schema":2,"items":[{{"branch":"main"}},{item},{{"branch":"stack/t1"}}]}}"#
                ),
            )
        })
        .collect();
    stack.list_fixtures(&fixtures)
}

fn is_copy(call: &helpers::Call) -> bool {
    call.argv.iter().any(|arg| arg == "copy-ignored")
}

#[test]
fn seed_copies_gitignored_files_from_the_named_thread() {
    let stack = Stack::with_manifest(SEED_MANIFEST);
    let fixtures = seed_fixtures(&stack, true);

    let out = stack
        .pot(&["up", "chat", "--thread", "t1"])
        .env("LIST_JSON_DIR", &fixtures)
        .output()
        .expect("run pot");

    assert!(out.status.success(), "status: {:?}", out.status);
    let calls = stack.calls();
    let copies: Vec<&helpers::Call> = calls.iter().filter(|call| is_copy(call)).collect();
    assert_eq!(copies.len(), 2, "one copy per repo: {:?}", calls);
    for call in &copies {
        assert_eq!(
            call.argv[call.argv.len() - 6..],
            [
                "step".to_string(),
                "copy-ignored".to_string(),
                "--from".to_string(),
                "stack/cache".to_string(),
                "--to".to_string(),
                "stack/t1".to_string(),
            ],
            "argv: {:?}",
            call.argv
        );
        assert_eq!(call.worktrunk_config, stack.config_path());
    }

    let devenv = calls
        .iter()
        .position(|call| call.argv[0].ends_with("fake-devenv"))
        .expect("devenv ran");
    let last_copy = calls.iter().rposition(is_copy).expect("copy ran");
    assert!(last_copy < devenv, "copy must run before devenv: {calls:?}");
}

#[test]
fn no_seed_means_no_copy() {
    let stack = Stack::new();
    let out = stack.pot(&["up", "chat"]).output().expect("run pot");

    assert!(out.status.success(), "status: {:?}", out.status);
    assert!(
        !stack.calls().iter().any(is_copy),
        "a profile without copy_ignored_from must not copy: {:?}",
        stack.calls()
    );
}

#[test]
fn a_missing_seed_worktree_is_a_warning_not_a_failure() {
    let stack = Stack::with_manifest(SEED_MANIFEST);
    let fixtures = seed_fixtures(&stack, false);

    let out = stack
        .pot(&["up", "chat", "--thread", "t1"])
        .env("LIST_JSON_DIR", &fixtures)
        .output()
        .expect("run pot");

    assert!(out.status.success(), "status: {:?}", out.status);
    assert!(!stack.calls().iter().any(is_copy), "nothing to copy");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("has no worktree"), "stderr:\n{stderr}");
}

#[test]
fn dry_run_prints_the_seed_copy() {
    let stack = Stack::with_manifest(SEED_MANIFEST);
    let fixtures = seed_fixtures(&stack, true);

    let out = stack
        .pot(&["up", "chat", "--thread", "t1", "--dry-run"])
        .env("LIST_JSON_DIR", &fixtures)
        .output()
        .expect("run pot");

    assert!(out.status.success(), "status: {:?}", out.status);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("copy-ignored --from stack/cache --to stack/t1"),
        "stdout:\n{stdout}"
    );
    assert!(!stack.calls().iter().any(is_copy), "dry run must not copy");
}

const TWIG_MANIFEST: &str = r#"
[stack]
default_branch = "main"
worktree_backend = "twig"

[repos.rig]
url = "git@example.com:rig.git"

[repos.ui]
url = "git@example.com:ui.git"

[profiles.chat]
repos = ["rig", "ui"]
devenv_dir = "profiles/chat"
"#;

fn is_twig(call: &helpers::Call) -> bool {
    call.argv[0].ends_with("fake-twig")
}

#[test]
fn twig_backend_creates_worktrees_without_a_worktrunk_switch() {
    let stack = Stack::with_manifest(TWIG_MANIFEST);
    let root = stack.root();

    let out = stack.pot(&["up", "chat"]).output().expect("run pot");

    assert!(out.status.success(), "status: {:?}", out.status);
    let calls = stack.calls();
    let twigs: Vec<&helpers::Call> = calls.iter().filter(|call| is_twig(call)).collect();
    assert_eq!(twigs.len(), 2, "one twig call per repo: {calls:?}");
    for repo in ["rig", "ui"] {
        let path = root.join("threads/chat").join(repo);
        let call = twigs
            .iter()
            .find(|call| call.argv.contains(&path.display().to_string()))
            .unwrap_or_else(|| panic!("no twig call for {repo}: {calls:?}"));
        assert_eq!(
            call.argv[call.argv.len() - 5..],
            [
                "new".to_string(),
                "-b".to_string(),
                "stack/chat".to_string(),
                path.display().to_string(),
                "main".to_string(),
            ]
        );
        assert!(path.is_dir(), "{} was not created", path.display());
    }
    assert!(
        !calls
            .iter()
            .any(|call| call.argv.iter().any(|arg| arg == "switch")),
        "twig backend must not call `wt switch`: {calls:?}"
    );
}

#[test]
fn twig_backend_dry_run_prints_the_twig_command() {
    let stack = Stack::with_manifest(TWIG_MANIFEST);

    let out = stack
        .pot(&["up", "chat", "--dry-run"])
        .output()
        .expect("run pot");

    assert!(out.status.success(), "status: {:?}", out.status);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("new -b stack/chat"), "stdout:\n{stdout}");
    assert!(
        !stack.calls().iter().any(is_twig),
        "dry run must not create worktrees"
    );
}

#[test]
fn twig_backend_leaves_an_existing_worktree_alone() {
    let stack = Stack::with_manifest(TWIG_MANIFEST);
    stack.thread("chat", &["rig", "ui"]);
    let list = stack.write(
        "branches.json",
        r#"{"schema":2,"items":[{"branch":"stack/chat"}]}"#,
    );

    let out = stack
        .pot(&["up", "chat"])
        .env("LIST_JSON", &list)
        .output()
        .expect("run pot");

    assert!(out.status.success(), "status: {:?}", out.status);
    assert!(
        !stack.calls().iter().any(is_twig),
        "a resumed twig thread must not call twig: {:?}",
        stack.calls()
    );
}
