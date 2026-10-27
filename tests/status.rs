mod helpers;

use std::path::Path;

use helpers::Stack;
use serde_json::json;

/// The `worktree.changes` object of a schema-2 `wt list` item.
#[derive(Clone, Copy)]
struct Changes {
    staged: bool,
    modified: bool,
    untracked: bool,
    renamed: bool,
    deleted: bool,
    conflicted: bool,
}

impl Changes {
    const CLEAN: Changes = Changes {
        staged: false,
        modified: false,
        untracked: false,
        renamed: false,
        deleted: false,
        conflicted: false,
    };

    const MODIFIED: Changes = Changes {
        modified: true,
        ..Changes::CLEAN
    };

    fn json(self) -> serde_json::Value {
        json!({
            "staged": self.staged,
            "modified": self.modified,
            "untracked": self.untracked,
            "renamed": self.renamed,
            "deleted": self.deleted,
            "conflicted": self.conflicted,
            "diff": {"added": 0, "deleted": 0},
        })
    }
}

/// A real `wt list --format=json` schema-2 payload: envelope with `schema`,
/// `repo`, `collected`, `items`; the thread's worktree plus the main one.
fn payload(clone: &Path, worktree: &Path, branch: &str, ahead: i64, changes: Changes) -> String {
    let head = json!({
        "sha": "74e3747ec6cd9934e785a27e0cb2d0c412145942",
        "short_sha": "74e3747",
        "subject": "init",
        "committed_at": "2026-10-27T08:21:56Z",
    });
    json!({
        "schema": 2,
        "repo": {"default_branch": "main"},
        "collected": {"ci": false, "summary": false},
        "items": [
            {
                "branch": "main",
                "head": head,
                "worktree": {
                    "path": clone.display().to_string(),
                    "main": true,
                    "current": true,
                    "previous": true,
                    "detached": false,
                    "branch_mismatch": false,
                    "duplicate_branch": false,
                    "changes": Changes::CLEAN.json(),
                },
                "display": {"state": "is_main", "symbols": "^", "statusline": "main"},
            },
            {
                "branch": branch,
                "head": head,
                "worktree": {
                    "path": worktree.display().to_string(),
                    "main": false,
                    "current": false,
                    "previous": false,
                    "detached": false,
                    "branch_mismatch": true,
                    "duplicate_branch": false,
                    "changes": changes.json(),
                },
                "default_branch": {
                    "ahead": ahead,
                    "behind": 0,
                    "diff": {"added": 0, "deleted": 0},
                    "orphan": false,
                    "merge_conflicts": false,
                },
                "display": {
                    "state": if ahead > 0 {"ahead"} else {"empty"},
                    "symbols": if ahead > 0 {"↑"} else {"_"},
                    "statusline": branch,
                },
            },
        ],
    })
    .to_string()
}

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
            payload(
                &clone("rig"),
                &worktree("rig"),
                "stack/chat",
                0,
                Changes::CLEAN,
            ),
        ),
        (
            "ui",
            payload(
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
        "REPO  BRANCH      STATE  AHEAD  PATH\n\
         rig   stack/chat  clean  -      {}\n\
         ui    stack/chat  dirty  ↑1     {}\n",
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
            payload(
                &clone("rig"),
                &worktree("rig"),
                "stack/chat",
                0,
                Changes::CLEAN,
            ),
        ),
        (
            "ui",
            payload(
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
        "REPO  BRANCH      STATE  AHEAD  PATH\n\
         rig   stack/chat  clean  -      {}\n",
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
            payload(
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
            payload(
                &clone("rig"),
                &root.join("threads/alpha/rig"),
                "stack/alpha",
                0,
                Changes::CLEAN,
            ),
        ),
        (
            "ui",
            payload(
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
        "thread: alpha\n\
         REPO  BRANCH       STATE  AHEAD  PATH\n\
         rig   stack/alpha  clean  -      {}\n\
         thread: beta\n\
         REPO  BRANCH      STATE  AHEAD  PATH\n\
         ui    stack/beta  clean  -      {}\n",
        root.join("threads/alpha/rig").display(),
        root.join("threads/beta/ui").display(),
    );
    assert_eq!(stdout, expected);
}

#[test]
fn a_failing_wt_list_exits_1_and_names_the_repo_and_thread() {
    let stack = Stack::new();
    let root = stack.root();
    stack.thread("chat", &["rig"]);
    let lists = stack.list_fixtures(&[(
        "rig",
        payload(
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
fn a_null_conflict_flag_still_reports_dirty() {
    let stack = Stack::new();
    let root = stack.root();
    let clone = root.join("repos/ui");
    let worktree = root.join("threads/chat/ui");
    stack.thread("chat", &["ui"]);
    let json = payload(&clone, &worktree, "stack/chat", 0, Changes::MODIFIED)
        .replace(r#""conflicted":false"#, r#""conflicted":null"#);
    let lists = stack.list_fixtures(&[("ui", json)]);

    let out = stack
        .pot(&["status", "chat", "--json"])
        .env("LIST_JSON_DIR", &lists)
        .output()
        .expect("run pot");

    assert!(out.status.success(), "status: {:?}", out.status);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains(r#""dirty":true"#), "{stdout}");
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
            payload(
                &clone("rig"),
                &worktree("rig"),
                "stack/chat",
                0,
                Changes::CLEAN,
            ),
        ),
        (
            "ui",
            payload(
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
            r#""repo":"rig","branch":"stack/chat","path":"{}","#,
            r#""modified":false,"untracked":false,"ahead":0,"behind":0,"dirty":false"#,
            "}},{{",
            r#""repo":"ui","branch":"stack/chat","path":"{}","#,
            r#""modified":true,"untracked":false,"ahead":1,"behind":0,"dirty":true"#,
            "}}]\n",
        ),
        worktree("rig").display(),
        worktree("ui").display(),
    );
    assert_eq!(stdout, expected);
}
