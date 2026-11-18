mod helpers;

use helpers::{list_payload, Changes, Stack};

#[test]
fn table_shows_a_dirty_ahead_worktree() {
    let stack = Stack::new();
    let root = stack.root();
    let clone = |repo: &str| root.join("repos").join(repo);
    let worktree = |repo: &str| root.join("threads/chat").join(repo);
    stack.thread("chat", &["rig", "ui"]);
    let lists = stack.list_fixtures(&[
        (
            "rig",
            list_payload(
                &clone("rig"),
                &worktree("rig"),
                "stack/chat",
                0,
                Changes::CLEAN,
            ),
        ),
        (
            "ui",
            list_payload(
                &clone("ui"),
                &worktree("ui"),
                "stack/chat",
                1,
                Changes::MODIFIED,
            ),
        ),
    ]);

    let out = stack
        .pot(&["status", "chat"])
        .env("LIST_JSON_DIR", &lists)
        .output()
        .expect("run pot");

    assert!(out.status.success(), "status: {:?}", out.status);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let expected = format!(
        "THREAD  REPO  BRANCH      STATE  AHEAD  PATH\n\
         chat    rig   stack/chat  clean  -      {}\n\
         chat    ui    stack/chat  dirty  ↑1     {}\n",
        worktree("rig").display(),
        worktree("ui").display(),
    );
    assert_eq!(stdout, expected);
}

#[test]
fn a_worktree_missing_from_the_list_is_skipped() {
    let stack = Stack::new();
    let root = stack.root();
    let clone = |repo: &str| root.join("repos").join(repo);
    let worktree = |repo: &str| root.join("threads/chat").join(repo);
    stack.thread("chat", &["rig", "ui"]);
    let lists = stack.list_fixtures(&[
        (
            "rig",
            list_payload(
                &clone("rig"),
                &worktree("rig"),
                "stack/chat",
                0,
                Changes::CLEAN,
            ),
        ),
        (
            "ui",
            list_payload(
                &clone("ui"),
                &worktree("ui"),
                "stack/chat",
                0,
                Changes::CLEAN,
            )
            .replace(&worktree("ui").display().to_string(), "/elsewhere/ui"),
        ),
    ]);

    let out = stack
        .pot(&["status", "chat"])
        .env("LIST_JSON_DIR", &lists)
        .output()
        .expect("run pot");

    assert!(out.status.success(), "status: {:?}", out.status);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let expected = format!(
        "THREAD  REPO  BRANCH      STATE  AHEAD  PATH\n\
         chat    rig   stack/chat  clean  -      {}\n",
        worktree("rig").display(),
    );
    assert_eq!(stdout, expected);
    assert!(!stdout.contains("ui"), "{stdout}");
}

#[test]
fn malformed_list_json_exits_1_and_names_the_repo() {
    let stack = Stack::new();
    let root = stack.root();
    let clone = |repo: &str| root.join("repos").join(repo);
    let worktree = |repo: &str| root.join("threads/chat").join(repo);
    stack.thread("chat", &["rig", "ui"]);
    let lists = stack.list_fixtures(&[
        (
            "rig",
            list_payload(
                &clone("rig"),
                &worktree("rig"),
                "stack/chat",
                0,
                Changes::CLEAN,
            ),
        ),
        ("ui", "{not json".to_string()),
    ]);

    let out = stack
        .pot(&["status", "chat"])
        .env("LIST_JSON_DIR", &lists)
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "status: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("ui"), "{stderr}");
    assert!(stderr.contains("chat"), "{stderr}");
    assert!(out.stdout.is_empty(), "stdout: {:?}", out.stdout);
}

#[test]
fn no_argument_reports_every_thread_sorted() {
    let stack = Stack::new();
    let root = stack.root();
    let clone = |repo: &str| root.join("repos").join(repo);
    stack.thread("beta", &["ui"]);
    stack.thread("alpha", &["rig"]);
    let lists = stack.list_fixtures(&[
        (
            "rig",
            list_payload(
                &clone("rig"),
                &root.join("threads/alpha/rig"),
                "stack/alpha",
                0,
                Changes::CLEAN,
            ),
        ),
        (
            "ui",
            list_payload(
                &clone("ui"),
                &root.join("threads/beta/ui"),
                "stack/beta",
                0,
                Changes::CLEAN,
            ),
        ),
    ]);

    let out = stack
        .pot(&["status"])
        .env("LIST_JSON_DIR", &lists)
        .output()
        .expect("run pot");

    assert!(out.status.success(), "status: {:?}", out.status);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let expected = format!(
        "THREAD  REPO  BRANCH       STATE  AHEAD  PATH\n\
         alpha   rig   stack/alpha  clean  -      {}\n\
         beta    ui    stack/beta   clean  -      {}\n",
        root.join("threads/alpha/rig").display(),
        root.join("threads/beta/ui").display(),
    );
    assert_eq!(stdout, expected);
}

#[test]
fn status_from_inside_a_thread_selects_that_thread() {
    let stack = Stack::new();
    let root = stack.root();
    stack.thread("alpha", &["rig"]);
    stack.thread("beta", &["ui"]);
    let lists = stack.list_fixtures(&[
        (
            "rig",
            list_payload(
                &root.join("repos/rig"),
                &root.join("threads/alpha/rig"),
                "stack/alpha",
                0,
                Changes::CLEAN,
            ),
        ),
        (
            "ui",
            list_payload(
                &root.join("repos/ui"),
                &root.join("threads/beta/ui"),
                "stack/beta",
                0,
                Changes::CLEAN,
            ),
        ),
    ]);

    let out = stack
        .pot(&["status"])
        .current_dir(root.join("threads/beta/ui"))
        .env("LIST_JSON_DIR", &lists)
        .output()
        .expect("run pot");

    assert!(out.status.success(), "status: {:?}", out.status);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("beta"), "{stdout}");
    assert!(!stdout.contains("alpha"), "{stdout}");
    assert_eq!(stdout.lines().count(), 2, "{stdout}");
}

#[test]
fn json_for_every_thread_names_each_row() {
    let stack = Stack::new();
    let root = stack.root();
    stack.thread("alpha", &["rig"]);
    stack.thread("beta", &["ui"]);
    let lists = stack.list_fixtures(&[
        (
            "rig",
            list_payload(
                &root.join("repos/rig"),
                &root.join("threads/alpha/rig"),
                "stack/alpha",
                0,
                Changes::CLEAN,
            ),
        ),
        (
            "ui",
            list_payload(
                &root.join("repos/ui"),
                &root.join("threads/beta/ui"),
                "stack/beta",
                0,
                Changes::CLEAN,
            ),
        ),
    ]);

    let out = stack
        .pot(&["status", "--json"])
        .env("LIST_JSON_DIR", &lists)
        .output()
        .expect("run pot");

    assert!(out.status.success(), "status: {:?}", out.status);
    let rows: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("status --json is valid JSON");
    let threads: Vec<&str> = rows
        .as_array()
        .expect("array")
        .iter()
        .map(|row| row["thread"].as_str().expect("thread"))
        .collect();
    assert_eq!(threads, vec!["alpha", "beta"]);
}

#[test]
fn a_failing_wt_list_exits_1_and_names_the_repo_and_thread() {
    let stack = Stack::new();
    let root = stack.root();
    stack.thread("chat", &["rig"]);
    let lists = stack.list_fixtures(&[(
        "rig",
        list_payload(
            &root.join("repos/rig"),
            &root.join("threads/chat/rig"),
            "stack/chat",
            0,
            Changes::CLEAN,
        ),
    )]);

    let out = stack
        .pot(&["status", "chat"])
        .env("LIST_JSON_DIR", &lists)
        .env("LIST_EXIT", "1")
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "status: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("rig"), "{stderr}");
    assert!(stderr.contains("chat"), "{stderr}");
}

#[test]
fn a_null_conflict_flag_on_a_clean_payload_is_not_dirty() {
    let stack = Stack::new();
    let root = stack.root();
    let clone = root.join("repos/ui");
    let worktree = root.join("threads/chat/ui");
    stack.thread("chat", &["ui"]);
    let json = list_payload(&clone, &worktree, "stack/chat", 0, Changes::CLEAN)
        .replace(r#""conflicted":false"#, r#""conflicted":null"#);
    let lists = stack.list_fixtures(&[("ui", json)]);

    let out = stack
        .pot(&["status", "chat", "--json"])
        .env("LIST_JSON_DIR", &lists)
        .output()
        .expect("run pot");

    assert!(out.status.success(), "status: {:?}", out.status);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains(r#""dirty":false"#), "{stdout}");
}

#[test]
fn unknown_thread_is_a_usage_error() {
    let stack = Stack::new();
    stack.thread("chat", &["rig"]);

    let out = stack.pot(&["status", "nope"]).output().expect("run pot");

    assert_eq!(out.status.code(), Some(2), "status: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("unknown thread 'nope'"), "{stderr}");
    assert!(stack.calls().is_empty(), "status ran wt");
}

#[test]
fn json_with_no_threads_is_an_empty_array() {
    let stack = Stack::new();

    let out = stack.pot(&["status", "--json"]).output().expect("run pot");

    assert!(out.status.success(), "status: {:?}", out.status);
    assert_eq!(String::from_utf8_lossy(&out.stdout), "[]\n");
}

#[test]
fn json_emits_the_rows_as_one_array() {
    let stack = Stack::new();
    let root = stack.root();
    let clone = |repo: &str| root.join("repos").join(repo);
    let worktree = |repo: &str| root.join("threads/chat").join(repo);
    stack.thread("chat", &["rig", "ui"]);
    let lists = stack.list_fixtures(&[
        (
            "rig",
            list_payload(
                &clone("rig"),
                &worktree("rig"),
                "stack/chat",
                0,
                Changes::CLEAN,
            ),
        ),
        (
            "ui",
            list_payload(
                &clone("ui"),
                &worktree("ui"),
                "stack/chat",
                1,
                Changes::MODIFIED,
            ),
        ),
    ]);

    let out = stack
        .pot(&["status", "chat", "--json"])
        .env("LIST_JSON_DIR", &lists)
        .output()
        .expect("run pot");

    assert!(out.status.success(), "status: {:?}", out.status);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let expected = format!(
        concat!(
            "[{{",
            r#""thread":"chat","repo":"rig","branch":"stack/chat","path":"{}","#,
            r#""modified":false,"untracked":false,"ahead":0,"behind":0,"dirty":false"#,
            "}},{{",
            r#""thread":"chat","repo":"ui","branch":"stack/chat","path":"{}","#,
            r#""modified":true,"untracked":false,"ahead":1,"behind":0,"dirty":true"#,
            "}}]\n",
        ),
        worktree("rig").display(),
        worktree("ui").display(),
    );
    assert_eq!(stdout, expected);
}

#[cfg(unix)]
#[test]
fn a_symlinked_root_still_produces_rows() {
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
            Changes::CLEAN,
        ),
    )]);

    let out = stack
        .pot(&["status", "chat"])
        .env("POT_ROOT", &link)
        .env("LIST_JSON_DIR", &lists)
        .output()
        .expect("run pot");

    assert!(out.status.success(), "status: {:?}", out.status);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let expected = format!(
        "THREAD  REPO  BRANCH      STATE  AHEAD  PATH\n\
         chat    rig   stack/chat  clean  -      {}\n",
        root.join("threads/chat/rig").display(),
    );
    assert_eq!(stdout, expected);
}

#[cfg(unix)]
#[test]
fn a_symlinked_worktree_path_still_matches() {
    let stack = Stack::new();
    let root = stack.root();
    let link = root.join("link");
    std::os::unix::fs::symlink(root, &link).expect("symlink");
    stack.thread("chat", &["rig"]);
    let lists = stack.list_fixtures(&[(
        "rig",
        list_payload(
            &root.join("repos/rig"),
            &link.join("threads/chat/rig"),
            "stack/chat",
            0,
            Changes::CLEAN,
        ),
    )]);

    let out = stack
        .pot(&["status", "chat"])
        .env("LIST_JSON_DIR", &lists)
        .output()
        .expect("run pot");

    assert!(out.status.success(), "status: {:?}", out.status);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let expected = format!(
        "THREAD  REPO  BRANCH      STATE  AHEAD  PATH\n\
         chat    rig   stack/chat  clean  -      {}\n",
        root.join("threads/chat/rig").display(),
    );
    assert_eq!(stdout, expected);
}

#[test]
fn a_newer_list_schema_is_refused_with_an_upgrade_hint() {
    let stack = Stack::new();
    let root = stack.root();
    stack.thread("chat", &["rig"]);
    let payload = list_payload(
        &root.join("repos/rig"),
        &root.join("threads/chat/rig"),
        "stack/chat",
        0,
        Changes::CLEAN,
    )
    .replace("\"schema\":2", "\"schema\":3");
    let lists = stack.list_fixtures(&[("rig", payload)]);

    let out = stack
        .pot(&["status", "chat"])
        .env("LIST_JSON_DIR", &lists)
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "status: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("JSON schema 3"), "{stderr}");
    assert!(stderr.contains("upgrade pot"), "{stderr}");
}

#[test]
fn a_thread_name_that_is_a_path_is_a_usage_error() {
    let stack = Stack::new();
    let root = stack.root();
    stack.thread("chat", &["rig"]);
    std::fs::create_dir_all(root.join("escape/rig")).expect("create outside dir");

    let out = stack
        .pot(&["status", "../escape"])
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(2), "status: {:?}", out.status);
    assert!(stack.calls().is_empty(), "status ran wt");
}
