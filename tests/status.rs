mod helpers;

use helpers::Stack;
use serde_json::Value;

fn stdout(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// `pot status <thread> --json`, parsed; panics unless it exits 0.
fn rows(stack: &Stack, thread: &str) -> Vec<Value> {
    let out = stack
        .pot(&["status", thread, "--json"])
        .output()
        .expect("run pot");
    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    serde_json::from_str::<Vec<Value>>(&stdout(&out)).expect("status JSON")
}

fn row<'a>(rows: &'a [Value], repo: &str) -> &'a Value {
    rows.iter()
        .find(|row| row["repo"] == repo)
        .unwrap_or_else(|| panic!("no row for {repo}: {rows:?}"))
}

#[test]
fn table_shows_a_dirty_ahead_worktree() {
    let stack = Stack::real();
    stack.real_thread("chat", &["rig", "ui"]);
    let ui = stack.worktree("chat", "ui");
    stack.commit(&ui, "feature.txt", "work\n", "feature");
    std::fs::write(ui.join("README"), "changed\n").expect("modify");

    let out = stack.pot(&["status", "chat"]).output().expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    let expected = format!(
        "THREAD  REPO  BRANCH      STATE  AHEAD  PATH\n\
         chat    rig   stack/chat  clean  -      {}\n\
         chat    ui    stack/chat  dirty  ↑1     {}\n",
        stack.worktree("chat", "rig").display(),
        ui.display(),
    );
    assert_eq!(stdout(&out), expected);
}

#[test]
fn each_kind_of_local_change_is_dirty_and_ignored_files_are_not() {
    let stack = Stack::real();
    stack.real_thread("chat", &["rig", "ui"]);
    let rig = stack.worktree("chat", "rig");
    let ui = stack.worktree("chat", "ui");
    stack.commit(&rig, ".gitignore", "target/\n", "ignore target");
    std::fs::create_dir_all(rig.join("target")).expect("mkdir");
    std::fs::write(rig.join("target/out"), "build\n").expect("write ignored");
    std::fs::write(ui.join("notes.txt"), "scratch\n").expect("write untracked");

    let rows = rows(&stack, "chat");

    let rig = row(&rows, "rig");
    assert_eq!(rig["dirty"], false, "{rig}");
    let ui = row(&rows, "ui");
    assert_eq!(ui["dirty"], true, "{ui}");
    assert_eq!(ui["untracked"], true, "{ui}");
    assert_eq!(ui["modified"], false, "{ui}");
}

#[test]
fn a_staged_or_deleted_file_is_dirty() {
    let stack = Stack::real();
    stack.real_thread("chat", &["rig", "ui"]);
    let rig = stack.worktree("chat", "rig");
    std::fs::write(rig.join("new.txt"), "x\n").expect("write");
    stack.git(&rig, &["add", "new.txt"]);
    std::fs::remove_file(stack.worktree("chat", "ui").join("README")).expect("delete");

    let rows = rows(&stack, "chat");

    assert_eq!(row(&rows, "rig")["dirty"], true);
    assert_eq!(row(&rows, "ui")["dirty"], true);
}

#[test]
fn a_directory_that_is_not_a_worktree_gets_no_row() {
    let stack = Stack::real();
    stack.real_thread("chat", &["rig"]);
    stack.bare_thread_dir("chat", &["ui"]);

    let rows = rows(&stack, "chat");

    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["repo"], "rig");
}

#[test]
fn no_argument_reports_every_thread_sorted() {
    let stack = Stack::real();
    stack.real_thread("zeta", &["rig"]);
    stack.real_thread("alpha", &["rig"]);

    let out = stack.pot(&["status"]).output().expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    let printed = stdout(&out);
    let threads: Vec<&str> = printed
        .lines()
        .skip(1)
        .map(|line| line.split_whitespace().next().unwrap_or_default())
        .collect();
    assert_eq!(threads, ["alpha", "zeta"]);
}

#[test]
fn status_from_inside_a_thread_selects_that_thread() {
    let stack = Stack::real();
    stack.real_thread("one", &["rig"]);
    stack.real_thread("two", &["rig"]);

    let out = stack
        .pot(&["status", "--json"])
        .current_dir(stack.worktree("two", "rig"))
        .output()
        .expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    let rows: Vec<Value> = serde_json::from_str(&stdout(&out)).expect("JSON");
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["thread"], "two");
}

#[test]
fn json_emits_every_field_of_a_row() {
    let stack = Stack::real();
    stack.real_thread("chat", &["rig"]);

    let rows = rows(&stack, "chat");

    let path = std::fs::canonicalize(stack.worktree("chat", "rig")).expect("canonical");
    assert_eq!(
        rows,
        vec![serde_json::json!({
            "thread": "chat",
            "repo": "rig",
            "branch": "stack/chat",
            "path": path.display().to_string(),
            "modified": false,
            "untracked": false,
            "ahead": 0,
            "behind": 0,
            "dirty": false,
        })]
    );
}

#[test]
fn behind_counts_ref_commits_the_thread_lacks() {
    let stack = Stack::real();
    stack.real_thread("chat", &["rig"]);
    stack.commit(&stack.clone_dir("rig"), "upstream.txt", "u\n", "upstream");
    stack.commit(
        &stack.clone_dir("rig"),
        "upstream2.txt",
        "u\n",
        "upstream 2",
    );

    let rows = rows(&stack, "chat");

    assert_eq!(row(&rows, "rig")["behind"], 2);
    assert_eq!(row(&rows, "rig")["ahead"], 0);
}

#[test]
fn a_detached_worktree_reports_a_dash_branch() {
    let stack = Stack::real();
    stack.real_thread("chat", &["rig"]);
    stack.git(
        &stack.worktree("chat", "rig"),
        &["checkout", "-q", "--detach"],
    );

    let rows = rows(&stack, "chat");

    assert_eq!(row(&rows, "rig")["branch"], "-");
}

/// Three commits on the thread branch of `rig`: a.txt, b.txt, c.txt.
fn three_commits(stack: &Stack) -> Vec<String> {
    stack.real_thread("chat", &["rig"]);
    let rig = stack.worktree("chat", "rig");
    ["a", "b", "c"]
        .iter()
        .map(|name| stack.commit(&rig, &format!("{name}.txt"), &format!("{name}\n"), name))
        .collect()
}

/// Squash-merge `commit` into the canonical clone's main, as a forge would.
fn squash_into_main(stack: &Stack, commit: &str) {
    let clone = stack.clone_dir("rig");
    stack.git(&clone, &["merge", "--squash", "-q", commit]);
    stack.git(&clone, &["commit", "-q", "-m", "squash"]);
}

#[test]
fn nothing_merged_counts_every_commit() {
    let stack = Stack::real_with_manifest(ONE_REPO);
    three_commits(&stack);

    assert_eq!(row(&rows(&stack, "chat"), "rig")["ahead"], 3);
}

#[test]
fn a_fully_squash_merged_branch_is_ahead_zero_even_after_the_ref_moves_on() {
    let stack = Stack::real_with_manifest(ONE_REPO);
    let commits = three_commits(&stack);
    squash_into_main(&stack, &commits[2]);
    stack.commit(
        &stack.clone_dir("rig"),
        "later.txt",
        "later\n",
        "later work",
    );

    let rows = rows(&stack, "chat");

    assert_eq!(row(&rows, "rig")["ahead"], 0);
    assert_eq!(row(&rows, "rig")["dirty"], false);
}

#[test]
fn a_partly_squash_merged_branch_counts_only_the_new_commits() {
    let stack = Stack::real_with_manifest(ONE_REPO);
    let commits = three_commits(&stack);
    squash_into_main(&stack, &commits[1]);

    assert_eq!(row(&rows(&stack, "chat"), "rig")["ahead"], 1);
}

#[test]
fn a_branch_that_conflicts_with_the_ref_counts_every_commit() {
    let stack = Stack::real_with_manifest(ONE_REPO);
    stack.real_thread("chat", &["rig"]);
    stack.commit(
        &stack.worktree("chat", "rig"),
        "README",
        "thread\n",
        "thread edit",
    );
    stack.commit(&stack.clone_dir("rig"), "README", "main\n", "main edit");

    assert_eq!(row(&rows(&stack, "chat"), "rig")["ahead"], 1);
}

#[test]
fn a_reverted_squash_never_reports_more_than_the_branch_or_zero() {
    let stack = Stack::real_with_manifest(ONE_REPO);
    let commits = three_commits(&stack);
    squash_into_main(&stack, &commits[2]);
    let clone = stack.clone_dir("rig");
    stack.git(&clone, &["revert", "--no-edit", "HEAD"]);

    let ahead = row(&rows(&stack, "chat"), "rig")["ahead"]
        .as_i64()
        .expect("ahead is a number");

    assert!((1..=3).contains(&ahead), "ahead {ahead}");
}

#[test]
fn ahead_is_measured_against_the_manifest_ref_not_main() {
    let stack = Stack::real_with_manifest(DEVELOP_REF);
    let clone = stack.clone_dir("rig");
    stack.git(&clone, &["branch", "develop", "main"]);
    stack.commit(&clone, "main-only.txt", "m\n", "main only");
    stack.real_root("chat");
    let path = stack.worktree("chat", "rig");
    std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    stack.git(
        &clone,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "stack/chat",
            &path.display().to_string(),
            "develop",
        ],
    );

    let rows = rows(&stack, "chat");

    assert_eq!(row(&rows, "rig")["ahead"], 0, "{rows:?}");
    assert_eq!(row(&rows, "rig")["behind"], 0, "{rows:?}");
}

const ONE_REPO: &str = r#"
[stack]
default_branch = "main"

[repos.rig]
url = "git@example.com:rig.git"

[profiles.chat]
repos = ["rig"]
"#;

const DEVELOP_REF: &str = r#"
[stack]
default_branch = "main"

[repos.rig]
url = "git@example.com:rig.git"
ref = "develop"

[profiles.chat]
repos = ["rig"]
"#;

#[test]
fn unknown_thread_is_a_usage_error() {
    let stack = Stack::real();
    stack.real_thread("chat", &["rig"]);

    let out = stack.pot(&["status", "nope"]).output().expect("run pot");

    assert_eq!(out.status.code(), Some(2), "stderr:\n{}", stderr(&out));
    assert!(
        stderr(&out).contains("unknown thread 'nope'"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn a_thread_name_that_is_a_path_is_a_usage_error() {
    let stack = Stack::real();
    stack.real_thread("chat", &["rig"]);
    std::fs::create_dir_all(stack.root().join("escape/rig")).expect("create outside dir");

    let out = stack
        .pot(&["status", "../escape"])
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(2), "stderr:\n{}", stderr(&out));
}

#[test]
fn json_with_no_threads_is_an_empty_array() {
    let stack = Stack::real();

    let out = stack.pot(&["status", "--json"]).output().expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    assert_eq!(stdout(&out), "[]\n");
}

#[test]
fn a_symlinked_root_still_produces_rows() {
    let stack = Stack::real();
    stack.real_thread("chat", &["rig"]);
    let link = stack.root().with_extension("link");
    std::os::unix::fs::symlink(stack.root(), &link).expect("symlink root");

    let out = stack
        .pot(&["status", "chat", "--json"])
        .env("POT_ROOT", &link)
        .output()
        .expect("run pot");

    let _ = std::fs::remove_file(&link);
    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    let rows: Vec<Value> = serde_json::from_str(&stdout(&out)).expect("JSON");
    assert_eq!(rows.len(), 1, "{rows:?}");
}

#[test]
fn a_git_failure_exits_1_and_names_the_repo_and_thread() {
    let stack = Stack::real();
    stack.real_thread("chat", &["rig"]);
    std::fs::write(stack.clone_dir("rig").join(".git/HEAD"), "garbage\n").expect("break repo");

    let out = stack.pot(&["status", "chat"]).output().expect("run pot");

    assert_eq!(out.status.code(), Some(1), "stderr:\n{}", stderr(&out));
    let err = stderr(&out);
    assert!(err.contains("repo 'rig' in thread 'chat'"), "{err}");
}
