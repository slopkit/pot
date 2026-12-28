//! `pot pull`: selection, preflight, pin movement, replay, and the picker.
//!
//! Every git call goes through the fake `git` from `helpers`, which records
//! exact argv and reads per-repo fixtures from `GIT_FIXTURES_DIR`, so the
//! assertions are about the command sequence, not only the exit code.

mod helpers;

use std::path::Path;

use helpers::Stack;
use pot::pull::{PickError, Picker, PickerStep};

/// A literal git argv, mirroring the builders in `src/argv.rs`.
fn origin(git: &str, path: &Path) -> Vec<String> {
    let path = path.display().to_string();
    [git, "-C", &path, "config", "--get", "remote.origin.url"]
        .map(str::to_string)
        .to_vec()
}

fn head(git: &str, path: &Path) -> Vec<String> {
    vec![
        git.into(),
        "-C".into(),
        path.display().to_string(),
        "rev-parse".into(),
        "--abbrev-ref".into(),
        "HEAD".into(),
    ]
}

fn status(git: &str, path: &Path) -> Vec<String> {
    vec![
        git.into(),
        "-C".into(),
        path.display().to_string(),
        "status".into(),
        "--porcelain".into(),
    ]
}

fn git_path(git: &str, path: &Path, name: &str) -> Vec<String> {
    vec![
        git.into(),
        "-C".into(),
        path.display().to_string(),
        "rev-parse".into(),
        "--git-path".into(),
        name.into(),
    ]
}

fn rev_count(git: &str, path: &Path, range: &str) -> Vec<String> {
    vec![
        git.into(),
        "-C".into(),
        path.display().to_string(),
        "rev-list".into(),
        "--count".into(),
        range.into(),
    ]
}

fn fetch(git: &str, path: &Path, remote: &str, reference: &str) -> Vec<String> {
    vec![
        git.into(),
        "-C".into(),
        path.display().to_string(),
        "fetch".into(),
        remote.into(),
        reference.into(),
    ]
}

fn merge(git: &str, path: &Path, target: &str) -> Vec<String> {
    vec![
        git.into(),
        "-C".into(),
        path.display().to_string(),
        "merge".into(),
        "--ff-only".into(),
        target.into(),
    ]
}

fn checkout(git: &str, path: &Path, reference: &str) -> Vec<String> {
    vec![
        git.into(),
        "-C".into(),
        path.display().to_string(),
        "checkout".into(),
        reference.into(),
    ]
}

fn rebase(git: &str, path: &Path, onto: &str) -> Vec<String> {
    vec![
        git.into(),
        "-C".into(),
        path.display().to_string(),
        "rebase".into(),
        onto.into(),
    ]
}

fn clone(git: &str, url: &str, target: &Path) -> Vec<String> {
    vec![
        git.into(),
        "clone".into(),
        url.into(),
        target.display().to_string(),
    ]
}

/// The git calls only, in order. The devenv running check does not
/// run in these tests, so this is the pull's own command sequence.
fn git_calls(stack: &Stack) -> Vec<Vec<String>> {
    let git = stack.git.display().to_string();
    stack
        .calls()
        .into_iter()
        .map(|call| call.argv)
        .filter(|argv| argv.first() == Some(&git))
        .collect()
}

fn verbs(calls: &[Vec<String>]) -> Vec<String> {
    calls
        .iter()
        .map(|argv| {
            argv.iter()
                .skip_while(|arg| arg.as_str() != "-C")
                .nth(2)
                .cloned()
                .unwrap_or_else(|| argv.get(1).cloned().unwrap_or_default())
        })
        .collect()
}

fn repo(stack: &Stack, name: &str) -> std::path::PathBuf {
    stack.root().join("repos").join(name)
}

fn worktree(stack: &Stack, thread: &str, name: &str) -> std::path::PathBuf {
    stack.worktree(thread, name)
}

/// A clean `chat` thread with `rig` and `ui`, its project marker, and a
/// canonical clone per repo (the fake stack already has those).
fn chat_thread(stack: &Stack) {
    stack.thread("chat", &["rig", "ui"]);
    stack.project("chat", "chat");
}

#[test]
fn pull_moves_the_pins_in_profile_order_then_replays_the_thread() {
    let stack = Stack::new();
    chat_thread(&stack);
    let fixtures = stack.git_fixtures(&[("rig", "behind", "1\n"), ("ui", "behind", "1\n")]);

    let out = stack
        .pot(&["pull", "chat"])
        .env("GIT_FIXTURES_DIR", &fixtures)
        .output()
        .expect("run pot");

    assert!(
        out.status.success(),
        "pull: {:?}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let git = stack.git.display().to_string();
    let mut expected = Vec::new();
    for name in ["rig", "ui"] {
        expected.push(git_path(
            &git,
            &worktree(&stack, "chat", name),
            "rebase-merge",
        ));
        expected.push(git_path(
            &git,
            &worktree(&stack, "chat", name),
            "rebase-apply",
        ));
    }
    for name in ["rig", "ui"] {
        expected.push(head(&git, &worktree(&stack, "chat", name)));
    }
    for name in ["rig", "ui"] {
        expected.push(status(&git, &worktree(&stack, "chat", name)));
    }
    for name in ["rig", "ui"] {
        expected.push(origin(&git, &repo(&stack, name)));
        expected.push(head(&git, &repo(&stack, name)));
        expected.push(status(&git, &repo(&stack, name)));
        expected.push(fetch(&git, &repo(&stack, name), "origin", "main"));
        expected.push(rev_count(&git, &repo(&stack, name), "origin/main..main"));
        expected.push(rev_count(&git, &repo(&stack, name), "main..origin/main"));
        expected.push(merge(&git, &repo(&stack, name), "origin/main"));
    }
    for name in ["rig", "ui"] {
        expected.push(rebase(&git, &worktree(&stack, "chat", name), "main"));
    }
    assert_eq!(git_calls(&stack), expected);

    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("2 pins updated, 0 already current, 1 threads replayed"),
        "{stderr}"
    );
    assert!(
        out.stdout.is_empty(),
        "stdout: {}",
        String::from_utf8_lossy(&out.stdout)
    );
}

#[test]
fn a_second_pull_reports_the_pins_as_already_current() {
    let stack = Stack::new();
    chat_thread(&stack);

    let out = stack.pot(&["pull", "chat"]).output().expect("run pot");

    assert!(
        out.status.success(),
        "pull: {:?}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("0 pins updated, 2 already current, 1 threads replayed"),
        "{stderr}"
    );
}

#[test]
fn one_repo_moves_that_repo_in_every_thread_that_lists_it() {
    let stack = Stack::with_manifest(
        r#"
[stack]
default_branch = "main"

[repos.rig]
url = "git@example.com:rig.git"

[repos.ui]
url = "git@example.com:ui.git"

[profiles.chat]
repos = ["rig", "ui"]
devenv_dir = "profiles/chat"

[profiles.ops]
repos = ["ui"]
devenv_dir = "profiles/ops"
"#,
    );
    chat_thread(&stack);
    // `ops` lists only `ui`, but its directory still holds a stale `rig`
    // worktree: pull must leave that one alone.
    stack.thread("ops", &["rig", "ui"]);
    stack.project("ops", "ops");
    let fixtures = stack.git_fixtures(&[("ui", "behind", "1\n")]);

    let out = stack
        .pot(&["pull", "chat", "ui"])
        .env("GIT_FIXTURES_DIR", &fixtures)
        .output()
        .expect("run pot");

    assert!(
        out.status.success(),
        "pull: {:?}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );

    let calls = git_calls(&stack);
    let fs: Vec<&Vec<String>> = calls
        .iter()
        .filter(|argv| argv.iter().any(|arg| arg == "fetch"))
        .collect();
    let root = stack.root();
    assert_eq!(
        fs,
        vec![&fetch(
            &stack.git.display().to_string(),
            &root.join("repos/ui"),
            "origin",
            "main"
        )]
    );

    let rebases: Vec<Vec<String>> = calls
        .into_iter()
        .filter(|argv| argv.iter().any(|arg| arg == "rebase"))
        .collect();
    let git = stack.git.display().to_string();
    assert_eq!(
        rebases,
        vec![
            rebase(&git, &stack.worktree("chat", "ui"), "main"),
            rebase(&git, &stack.worktree("ops", "ui"), "main"),
        ],
        "only the threads that list ui should replay"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("1 pins updated, 0 already current, 2 threads replayed"),
        "{stderr}"
    );
}

#[test]
fn the_profile_form_keeps_the_profile_repo_order() {
    let stack = Stack::with_manifest(
        r#"
[stack]
default_branch = "main"

[repos.rig]
url = "git@example.com:rig.git"

[repos.ui]
url = "git@example.com:ui.git"

[profiles.chat]
repos = ["ui", "rig"]
devenv_dir = "profiles/chat"
"#,
    );

    let out = stack.pot(&["pull", "chat"]).output().expect("run pot");

    assert!(
        out.status.success(),
        "pull: {:?}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let fetched: Vec<String> = git_calls(&stack)
        .into_iter()
        .filter(|argv| argv.iter().any(|arg| arg == "fetch"))
        .map(|argv| argv[2].clone())
        .collect();
    let root = stack.root();
    assert_eq!(
        fetched,
        vec![
            root.join("repos/ui").display().to_string(),
            root.join("repos/rig").display().to_string()
        ],
        "the profile's order wins over the manifest's name order"
    );
}

#[test]
fn a_repo_the_profile_does_not_list_is_a_usage_error() {
    let stack = Stack::new();

    let out = stack
        .pot(&["pull", "chat", "nope"])
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(2), "pull: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("repo 'nope' is not in profile 'chat'"),
        "{stderr}"
    );
    assert!(stderr.contains("profile repos: rig, ui"), "{stderr}");
    assert!(
        git_calls(&stack).is_empty(),
        "a usage error ran git: {:?}",
        git_calls(&stack)
    );
}

#[test]
fn all_covers_every_manifest_repo_in_repo_name_order() {
    let stack = Stack::with_manifest(
        r#"
[stack]
default_branch = "main"

[repos.zeta]
url = "git@example.com:zeta.git"

[repos.alpha]
url = "git@example.com:alpha.git"

[profiles.chat]
repos = ["zeta", "alpha"]
devenv_dir = "profiles/chat"
"#,
    );
    let fixtures = stack.git_fixtures(&[("alpha", "behind", "1\n"), ("zeta", "behind", "1\n")]);

    let out = stack
        .pot(&["pull", "--all"])
        .env("GIT_FIXTURES_DIR", &fixtures)
        .output()
        .expect("run pot");

    assert!(
        out.status.success(),
        "pull --all: {:?}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );

    let calls = git_calls(&stack);
    let heads: Vec<String> = calls
        .iter()
        .filter(|argv| argv.iter().any(|arg| arg == "--abbrev-ref"))
        .map(|argv| argv[2].clone())
        .collect();
    let root = stack.root();
    assert_eq!(
        heads,
        vec![
            root.join("repos/alpha").display().to_string(),
            root.join("repos/zeta").display().to_string()
        ],
        "--all follows the manifest's repo-name order"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("no threads to replay"),
        "no thread uses these repos: {stderr}"
    );
}

#[test]
fn all_with_a_profile_is_a_usage_error() {
    let stack = Stack::new();

    let out = stack
        .pot(&["pull", "--all", "chat"])
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(2), "pull: {:?}", out.status);
    assert!(git_calls(&stack).is_empty());
}

#[test]
fn no_argument_with_piped_stdin_is_a_usage_error() {
    let stack = Stack::new();

    let out = stack.pot(&["pull"]).output().expect("run pot");

    assert_eq!(out.status.code(), Some(2), "pull: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("needs a terminal on stdin"), "{stderr}");
    assert!(
        stderr.contains("pass a profile, a profile and repo, or --all"),
        "{stderr}"
    );
    assert!(git_calls(&stack).is_empty());
}

#[test]
fn the_picker_starts_with_everything_selected_and_confirms_with_a_blank_line() {
    let mut picker = Picker::new(vec!["api".into(), "web".into()]);

    let render = picker.render();
    assert!(render.contains("  1) [x] ALL"), "{render}");
    assert!(render.contains("  2) [x] api"), "{render}");
    assert!(render.contains("  3) [x] web"), "{render}");
    assert!(picker.all_selected());

    assert_eq!(
        picker.apply("\n"),
        Ok(PickerStep::Confirmed(vec!["api".into(), "web".into()]))
    );
}

#[test]
fn the_picker_toggles_one_repo_and_keeps_all_consistent() {
    let mut picker = Picker::new(vec!["api".into(), "web".into()]);

    assert_eq!(picker.apply("2\n"), Ok(PickerStep::Toggled));
    assert!(!picker.is_selected("api"));
    assert!(picker.is_selected("web"));
    assert!(!picker.all_selected());
    let render = picker.render();
    assert!(render.contains("  1) [ ] ALL"), "{render}");
    assert!(render.contains("  2) [ ] api"), "{render}");
    assert!(render.contains("  3) [x] web"), "{render}");

    assert_eq!(picker.apply("2\n"), Ok(PickerStep::Toggled));
    assert!(
        picker.all_selected(),
        "toggling the last repo back on sets ALL"
    );

    assert_eq!(picker.apply("2, 3\n"), Ok(PickerStep::Toggled));
    assert_eq!(picker.chosen(), Vec::<String>::new());
    assert_eq!(picker.apply("\n"), Ok(PickerStep::Confirmed(Vec::new())));
}

#[test]
fn the_picker_all_row_selects_and_clears_every_repo() {
    let mut picker = Picker::new(vec!["api".into(), "web".into()]);

    assert_eq!(picker.apply("1\n"), Ok(PickerStep::Toggled));
    assert_eq!(picker.chosen(), Vec::<String>::new());

    assert_eq!(picker.apply("1\n"), Ok(PickerStep::Toggled));
    assert!(picker.all_selected());
    assert_eq!(picker.chosen(), vec!["api".to_string(), "web".to_string()]);
}

#[test]
fn the_picker_refuses_numbers_that_are_not_in_the_list() {
    let mut picker = Picker::new(vec!["api".into()]);

    assert_eq!(picker.apply("9\n"), Err(PickError::OutOfRange(9)));
    assert_eq!(picker.apply("x\n"), Err(PickError::NotANumber));
    assert_eq!(picker.apply("0\n"), Err(PickError::OutOfRange(0)));
    assert!(picker.all_selected(), "a refused line changes nothing");
}

#[test]
fn a_thread_with_no_profile_marker_is_skipped_with_a_warning() {
    let stack = Stack::new();
    chat_thread(&stack);
    stack.thread("orphan", &["rig"]);

    let out = stack.pot(&["pull", "chat"]).output().expect("run pot");

    assert!(
        out.status.success(),
        "pull: {:?}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("thread orphan: no profile marker"),
        "{stderr}"
    );
    assert!(
        git_calls(&stack)
            .iter()
            .all(|argv| !argv.iter().any(|arg| arg.contains("orphan"))),
        "pull touched the skipped thread"
    );
}

#[test]
fn a_thread_whose_profile_vanished_is_skipped_with_a_warning() {
    let stack = Stack::new();
    chat_thread(&stack);
    stack.thread("lost", &["rig"]);
    stack.project("lost", "gone");

    let out = stack.pot(&["pull", "chat"]).output().expect("run pot");

    assert!(
        out.status.success(),
        "pull: {:?}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("thread lost: profile 'gone' is not in the manifest"),
        "{stderr}"
    );
    assert!(
        git_calls(&stack)
            .iter()
            .all(|argv| !argv.iter().any(|arg| arg.contains("lost"))),
        "pull touched the skipped thread"
    );
}

#[test]
fn a_missing_worktree_is_one_warning_and_the_other_repos_still_replay() {
    let stack = Stack::new();
    stack.thread("chat", &["ui"]);
    stack.project("chat", "chat");

    let out = stack.pot(&["pull", "chat"]).output().expect("run pot");

    assert!(
        out.status.success(),
        "pull: {:?}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        stderr
            .matches("repo rig: no worktree in thread chat")
            .count(),
        1,
        "{stderr}"
    );
    let rebases: Vec<Vec<String>> = git_calls(&stack)
        .into_iter()
        .filter(|argv| argv.iter().any(|arg| arg == "rebase"))
        .collect();
    let git = stack.git.display().to_string();
    assert_eq!(
        rebases,
        vec![rebase(&git, &stack.worktree("chat", "ui"), "main")]
    );
}

#[test]
fn a_directory_that_is_not_a_worktree_is_a_warning_and_a_skip() {
    let stack = Stack::new();
    stack.bare_thread_dir("chat", &["rig"]);
    stack.thread("chat", &["ui"]);
    stack.project("chat", "chat");

    let out = stack.pot(&["pull", "chat"]).output().expect("run pot");

    assert!(
        out.status.success(),
        "pull: {:?}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("is not a git worktree; skipped"),
        "{stderr}"
    );
    assert!(stderr.contains("thread chat"), "{stderr}");

    let calls = git_calls(&stack);
    assert!(
        calls
            .iter()
            .all(|argv| !argv.iter().any(|arg| arg.contains("chat/repos/rig"))),
        "pull ran git in a directory that is not a worktree: {calls:?}"
    );
    let rebases: Vec<Vec<String>> = calls
        .into_iter()
        .filter(|argv| argv.iter().any(|arg| arg == "rebase"))
        .collect();
    let git = stack.git.display().to_string();
    assert_eq!(
        rebases,
        vec![rebase(&git, &stack.worktree("chat", "ui"), "main")]
    );
}

#[test]
fn a_clean_detached_worktree_on_merged_work_switches_back_then_replays() {
    let stack = Stack::new();
    chat_thread(&stack);
    let fixtures = stack.git_fixtures(&[("rig", "worktree-head", "HEAD\n")]);

    let out = stack
        .pot(&["pull", "chat"])
        .env("GIT_FIXTURES_DIR", &fixtures)
        .output()
        .expect("run pot");

    assert_eq!(
        out.status.code(),
        Some(0),
        "pull: {:?}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("rig was on a detached HEAD; switching it back to stack/chat"),
        "{stderr}"
    );
    let calls = git_calls(&stack);
    let rig = worktree(&stack, "chat", "rig");
    let git = stack.git.display().to_string();
    let switch = calls
        .iter()
        .position(|argv| {
            argv == &vec![
                git.clone(),
                "-C".into(),
                rig.display().to_string(),
                "switch".into(),
                "stack/chat".into(),
            ]
        })
        .expect("pull did not switch rig back to stack/chat");
    let rebase = calls
        .iter()
        .position(|argv| argv == &rebase(&git, &rig, "main"))
        .expect("pull did not rebase rig");
    assert!(
        switch < rebase,
        "rig rebased before it was back on its branch"
    );
}

#[test]
fn a_dry_run_prints_the_switch_back() {
    let stack = Stack::new();
    chat_thread(&stack);
    let fixtures = stack.git_fixtures(&[("rig", "worktree-head", "HEAD\n")]);

    let out = stack
        .pot(&["pull", "chat", "--dry-run"])
        .env("GIT_FIXTURES_DIR", &fixtures)
        .output()
        .expect("run pot");

    assert_eq!(
        out.status.code(),
        Some(0),
        "pull: {:?}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("switch stack/chat"), "{stdout}");
    assert!(
        !verbs(&git_calls(&stack))
            .iter()
            .any(|verb| verb == "switch" || verb == "rebase"),
        "a dry run switched or rebased"
    );
}

#[test]
fn a_detached_commit_on_no_branch_skips_its_thread_and_the_others_replay() {
    let stack = Stack::new();
    chat_thread(&stack);
    // `other` has no rig worktree, so the rig fixtures below reach only `chat`.
    stack.thread("other", &["ui"]);
    stack.project("other", "chat");
    let fixtures = stack.git_fixtures(&[
        ("rig", "worktree-head", "HEAD\n"),
        ("rig", "merge-base-exit", "1\n"),
    ]);

    let out = stack
        .pot(&["pull", "chat"])
        .env("GIT_FIXTURES_DIR", &fixtures)
        .output()
        .expect("run pot");

    assert_eq!(
        out.status.code(),
        Some(0),
        "pull: {:?}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("its commit is on neither stack/chat nor main"),
        "{stderr}"
    );
    assert!(stderr.contains("thread skipped"), "{stderr}");

    let git = stack.git.display().to_string();
    let calls = git_calls(&stack);
    assert!(
        calls.contains(&rebase(&git, &worktree(&stack, "other", "ui"), "main")),
        "the other thread did not replay: {calls:?}"
    );
    for repo in ["rig", "ui"] {
        assert!(
            !calls.contains(&rebase(&git, &worktree(&stack, "chat", repo), "main")),
            "the skipped thread's {repo} was rebased"
        );
    }
}

#[test]
fn a_dirty_detached_worktree_skips_its_thread_with_a_warning() {
    let stack = Stack::new();
    chat_thread(&stack);
    let fixtures = stack.git_fixtures(&[
        ("rig", "worktree-head", "HEAD\n"),
        ("rig", "worktree-status", " M devenv.nix\n"),
    ]);

    let out = stack
        .pot(&["pull", "chat"])
        .env("GIT_FIXTURES_DIR", &fixtures)
        .output()
        .expect("run pot");

    assert_eq!(
        out.status.code(),
        Some(0),
        "pull: {:?}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("thread chat: repo rig"), "{stderr}");
    assert!(
        stderr.contains("detached HEAD and has local changes"),
        "{stderr}"
    );
    assert!(stderr.contains("thread skipped"), "{stderr}");
    let verbs = verbs(&git_calls(&stack));
    assert!(
        !verbs
            .iter()
            .any(|verb| verb == "switch" || verb == "rebase"),
        "a skipped thread was touched: {verbs:?}"
    );
    assert!(
        verbs.iter().any(|verb| verb == "fetch"),
        "the pins did not move: {verbs:?}"
    );
}

#[test]
fn a_conflict_reports_the_repos_already_replayed() {
    let stack = Stack::new();
    chat_thread(&stack);
    let fixtures = stack.git_fixtures(&[
        ("ui", "rebase-exit", "1\n"),
        ("ui", "rebase-leaves-state", "1\n"),
    ]);

    let out = stack
        .pot(&["pull", "chat"])
        .env("GIT_FIXTURES_DIR", &fixtures)
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "pull: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("repo ui in thread chat failed to rebase"),
        "{stderr}"
    );
    assert!(
        stderr.contains("replayed: chat/rig"),
        "the report does not list the replayed worktree: {stderr}"
    );
    assert!(!stderr.contains("replayed: none"), "{stderr}");
}

#[test]
fn a_dirty_selected_worktree_stops_before_any_pin_moves() {
    let stack = Stack::new();
    chat_thread(&stack);
    let fixtures = stack.git_fixtures(&[
        ("rig", "worktree-status", " M devenv.nix\n"),
        ("ui", "worktree-status", "?? notes.md\n"),
    ]);

    let out = stack
        .pot(&["pull", "chat"])
        .env("GIT_FIXTURES_DIR", &fixtures)
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "pull: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("thread chat has dirty worktrees in selected repos: rig, ui"),
        "{stderr}"
    );
    let verbs = verbs(&git_calls(&stack));
    assert!(
        !verbs.iter().any(|verb| verb == "fetch"
            || verb == "merge"
            || verb == "rebase"
            || verb == "checkout"),
        "a dirty worktree moved a ref: {verbs:?}"
    );
}

#[test]
fn a_dirty_worktree_in_an_unselected_repo_does_not_block() {
    let stack = Stack::new();
    chat_thread(&stack);
    let fixtures = stack.git_fixtures(&[("ui", "worktree-status", " M devenv.nix\n")]);

    let out = stack
        .pot(&["pull", "chat", "rig"])
        .env("GIT_FIXTURES_DIR", &fixtures)
        .output()
        .expect("run pot");

    assert!(
        out.status.success(),
        "pull: {:?}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn a_running_thread_stops_the_pull_with_a_down_hint() {
    let stack = Stack::new();
    chat_thread(&stack);

    let out = stack
        .pot(&["pull", "chat"])
        .env("PROCESSES_RUNNING", "1")
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "pull: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("thread 'chat' is still running"),
        "{stderr}"
    );
    assert!(stderr.contains("pot down chat --thread chat"), "{stderr}");
    assert!(stderr.contains("before pulling"), "{stderr}");
    assert!(!verbs(&git_calls(&stack)).iter().any(|verb| verb == "fetch"));
}

#[test]
fn a_worktree_mid_rebase_stops_with_continue_and_abort_hints() {
    let stack = Stack::new();
    chat_thread(&stack);
    std::fs::create_dir_all(stack.worktree("chat", "rig").join(".git/rebase-merge"))
        .expect("create rebase dir");

    let out = stack.pot(&["pull", "chat"]).output().expect("run pot");

    assert_eq!(out.status.code(), Some(1), "pull: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("repo rig in thread chat is mid-rebase"),
        "{stderr}"
    );
    assert!(stderr.contains("rebase --continue"), "{stderr}");
    assert!(stderr.contains("rebase --abort"), "{stderr}");
    assert!(stderr.contains("chat/repos/rig"), "{stderr}");
    assert!(!verbs(&git_calls(&stack)).iter().any(|verb| verb == "fetch"));
}

#[test]
fn a_canonical_clone_on_a_thread_branch_moves_its_ref_without_a_checkout() {
    let stack = Stack::new();
    chat_thread(&stack);
    let fixtures =
        stack.git_fixtures(&[("rig", "head", "stack/stack\n"), ("rig", "behind", "1\n")]);

    let out = stack
        .pot(&["pull", "chat", "rig"])
        .env("GIT_FIXTURES_DIR", &fixtures)
        .output()
        .expect("run pot");

    assert!(
        out.status.success(),
        "pull: {:?}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let git = stack.git.display().to_string();
    let clone = stack.root().join("repos/rig");
    let calls = git_calls(&stack);
    let clone_calls: Vec<Vec<String>> = calls
        .into_iter()
        .filter(|argv| argv.get(2) == Some(&clone.display().to_string()))
        .collect();
    assert_eq!(
        clone_calls,
        vec![
            origin(&git, &clone),
            head(&git, &clone),
            fetch(&git, &clone, "origin", "main"),
            rev_count(&git, &clone, "origin/main..main"),
            rev_count(&git, &clone, "main..origin/main"),
            vec![
                git.clone(),
                "-C".into(),
                clone.display().to_string(),
                "fetch".into(),
                ".".into(),
                "origin/main:main".into(),
            ],
        ],
        "no dirty check and no merge in a clone that holds a thread"
    );
}

#[test]
fn a_canonical_clone_on_a_detached_head_stops_the_run() {
    let stack = Stack::new();
    stack.thread("chat", &["ui"]);
    stack.project("chat", "chat");
    let fixtures = stack.git_fixtures(&[("rig", "head", "HEAD\n")]);

    let out = stack
        .pot(&["pull", "chat", "rig"])
        .env("GIT_FIXTURES_DIR", &fixtures)
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "pull: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("repo rig: canonical clone"), "{stderr}");
    assert!(stderr.contains("detached HEAD"), "{stderr}");
    assert!(
        !verbs(&git_calls(&stack)).iter().any(|verb| verb == "fetch"),
        "pull fetched into a detached clone"
    );
}

#[test]
fn a_local_ref_ahead_of_origin_stops_before_the_merge() {
    let stack = Stack::new();
    chat_thread(&stack);
    let fixtures = stack.git_fixtures(&[("rig", "ahead", "2\n")]);

    let out = stack
        .pot(&["pull", "chat"])
        .env("GIT_FIXTURES_DIR", &fixtures)
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "pull: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("2 commit(s)"), "{stderr}");
    assert!(stderr.contains("origin/main"), "{stderr}");
    let verbs = verbs(&git_calls(&stack));
    assert!(!verbs.iter().any(|verb| verb == "merge"), "{verbs:?}");
    assert!(!verbs.iter().any(|verb| verb == "rebase"), "{verbs:?}");
}

#[test]
fn a_dirty_canonical_clone_stops_the_run() {
    let stack = Stack::new();
    chat_thread(&stack);
    let fixtures = stack.git_fixtures(&[("rig", "clone-status", " M Cargo.lock\n")]);

    let out = stack
        .pot(&["pull", "chat"])
        .env("GIT_FIXTURES_DIR", &fixtures)
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "pull: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("repo rig: canonical clone"), "{stderr}");
    assert!(stderr.contains("local changes"), "{stderr}");
    assert!(!verbs(&git_calls(&stack)).iter().any(|verb| verb == "fetch"));
}

#[test]
fn a_missing_clone_is_created_then_checked_out() {
    let stack = Stack::new();
    chat_thread(&stack);
    stack.remove_clone("ui");

    let out = stack.pot(&["pull", "chat"]).output().expect("run pot");

    assert!(
        out.status.success(),
        "pull: {:?}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let git = stack.git.display().to_string();
    let root = stack.root();
    let expected = vec![
        clone(&git, "git@example.com:ui.git", &root.join("repos/ui")),
        checkout(&git, &root.join("repos/ui"), "main"),
        status(&git, &root.join("repos/ui")),
        fetch(&git, &root.join("repos/ui"), "origin", "main"),
        rev_count(&git, &root.join("repos/ui"), "origin/main..main"),
        rev_count(&git, &root.join("repos/ui"), "main..origin/main"),
        merge(&git, &root.join("repos/ui"), "origin/main"),
    ];
    let calls = git_calls(&stack);
    let ui_calls: Vec<Vec<String>> = calls
        .into_iter()
        .filter(|argv| {
            let ui = root.join("repos/ui").display().to_string();
            argv.iter().any(|arg| arg.contains(&ui))
        })
        .collect();
    assert_eq!(ui_calls, expected);
}

#[test]
fn a_failed_fetch_after_a_moved_pin_replays_nothing() {
    let stack = Stack::new();
    chat_thread(&stack);
    let fixtures = stack.git_fixtures(&[("rig", "behind", "1\n"), ("ui", "fetch-exit", "1\n")]);

    let out = stack
        .pot(&["pull", "chat"])
        .env("GIT_FIXTURES_DIR", &fixtures)
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "pull: {:?}", out.status);
    let calls = git_calls(&stack);
    assert!(
        calls
            .iter()
            .any(|argv| argv.iter().any(|arg| arg == "merge")
                && argv.iter().any(|arg| arg.contains("repos/rig"))),
        "the first pin never moved"
    );
    assert!(
        !verbs(&calls).iter().any(|verb| verb == "rebase"),
        "a thread replayed after a failed pin: {:?}",
        verbs(&calls)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("pins already updated: rig"), "{stderr}");
    assert!(stderr.contains("error: fetch exploded"), "{stderr}");
}

#[test]
fn a_rebase_conflict_stops_at_the_first_thread_and_reports_progress() {
    let stack = Stack::new();
    for thread in ["aaa", "zzz"] {
        stack.thread(thread, &["rig"]);
        stack.project(thread, "chat");
    }
    let fixtures = stack.git_fixtures(&[
        ("rig", "rebase-exit", "1\n"),
        ("rig", "rebase-leaves-state", "1\n"),
    ]);

    let out = stack
        .pot(&["pull", "chat"])
        .env("GIT_FIXTURES_DIR", &fixtures)
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "pull: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("repo rig in thread aaa failed to rebase onto main"),
        "{stderr}"
    );
    assert!(stderr.contains("aaa/repos/rig"), "{stderr}");
    assert!(stderr.contains("rebase --continue"), "{stderr}");
    assert!(stderr.contains("rebase --abort"), "{stderr}");
    assert!(stderr.contains("replayed: none"), "{stderr}");

    let rebases: Vec<Vec<String>> = git_calls(&stack)
        .into_iter()
        .filter(|argv| argv.iter().any(|arg| arg == "rebase"))
        .collect();
    assert_eq!(
        rebases.len(),
        1,
        "pull kept rebasing after the first conflict: {rebases:?}"
    );
    assert!(
        !rebases[0].iter().any(|arg| arg.contains("zzz")),
        "the later thread was replayed"
    );
}

#[test]
fn a_rebase_that_fails_without_leaving_a_rebase_says_so() {
    let stack = Stack::new();
    chat_thread(&stack);
    let fixtures = stack.git_fixtures(&[("rig", "rebase-exit", "1\n")]);

    let out = stack
        .pot(&["pull", "chat"])
        .env("GIT_FIXTURES_DIR", &fixtures)
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "pull: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("not mid-rebase"), "{stderr}");
    assert!(stderr.contains("chat/repos/rig"), "{stderr}");
}

#[test]
fn a_dry_run_prints_the_commands_and_runs_none_of_them() {
    let stack = Stack::new();
    chat_thread(&stack);
    let fixtures = stack.git_fixtures(&[("rig", "behind", "1\n"), ("ui", "behind", "1\n")]);

    let out = stack
        .pot(&["pull", "chat", "--dry-run"])
        .env("GIT_FIXTURES_DIR", &fixtures)
        .output()
        .expect("run pot");

    assert!(
        out.status.success(),
        "pull --dry-run: {:?}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );

    let stdout = String::from_utf8_lossy(&out.stdout);
    let root = stack.root();
    let git = stack.git.display().to_string();
    let mut expected = Vec::new();
    for repo in ["rig", "ui"] {
        expected.push(format!(
            "{git} -C {} fetch origin main",
            root.join("repos").join(repo).display()
        ));
        expected.push(format!(
            "{git} -C {} merge --ff-only origin/main",
            root.join("repos").join(repo).display()
        ));
    }
    for repo in ["rig", "ui"] {
        expected.push(format!(
            "{git} -C {} rebase main",
            stack.worktree("chat", repo).display()
        ));
    }
    let printed: Vec<&str> = stdout.lines().collect();
    assert_eq!(printed, expected, "stdout:\n{stdout}");

    let verbs = verbs(&git_calls(&stack));
    for mutating in ["clone", "checkout", "fetch", "merge", "rebase"] {
        assert!(
            !verbs.iter().any(|verb| verb == mutating),
            "dry run ran {mutating}: {verbs:?}"
        );
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stderr.contains("pins updated"), "{stderr}");
}

#[test]
fn a_dry_run_still_fails_on_a_dirty_worktree() {
    let stack = Stack::new();
    chat_thread(&stack);
    let fixtures = stack.git_fixtures(&[("rig", "worktree-status", " M devenv.nix\n")]);

    let out = stack
        .pot(&["pull", "chat", "--dry-run"])
        .env("GIT_FIXTURES_DIR", &fixtures)
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "pull: {:?}", out.status);
    let verbs = verbs(&git_calls(&stack));
    assert!(
        !verbs.iter().any(|verb| verb == "fetch"
            || verb == "merge"
            || verb == "rebase"
            || verb == "clone"
            || verb == "checkout"),
        "{verbs:?}"
    );
}

#[test]
fn a_dry_run_prints_the_clone_and_checkout_for_a_missing_clone() {
    let stack = Stack::new();
    chat_thread(&stack);
    stack.remove_clone("ui");

    let out = stack
        .pot(&["pull", "chat", "--dry-run"])
        .output()
        .expect("run pot");

    assert!(
        out.status.success(),
        "pull --dry-run: {:?}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let root = stack.root();
    let ui = root.join("repos/ui").display().to_string();
    assert!(
        stdout.contains(&format!("git clone git@example.com:ui.git {ui}")),
        "{stdout}"
    );
    assert!(
        stdout.contains(&format!("git -C {ui} checkout main")),
        "{stdout}"
    );
    assert!(
        stdout.contains(&format!("git -C {ui} fetch origin main")),
        "{stdout}"
    );
    assert!(
        stdout.contains(&format!("git -C {ui} merge --ff-only origin/main")),
        "{stdout}"
    );
    assert!(
        git_calls(&stack)
            .iter()
            .all(|argv| !argv.iter().any(|arg| arg.contains(&ui))),
        "the dry run touched the missing clone"
    );
}

#[test]
fn pull_works_without_devenv() {
    let stack = Stack::new();
    chat_thread(&stack);

    let out = stack
        .pot(&["pull", "chat"])
        .env("POT_DEVENV", stack.root().join("no-devenv"))
        .output()
        .expect("run pot");

    assert!(
        out.status.success(),
        "pull: {:?}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !verbs(&git_calls(&stack)).is_empty(),
        "pull did not use git"
    );
}

#[test]
fn a_leading_dash_ref_is_refused_before_git_runs() {
    let stack = Stack::with_manifest(
        r#"
[stack]
default_branch = "main"

[repos.rig]
url = "git@example.com:rig.git"
ref = "--upload-pack=touch /tmp/pot-pull"

[profiles.chat]
repos = ["rig"]
devenv_dir = "profiles/chat"
"#,
    );

    let out = stack.pot(&["pull", "chat"]).output().expect("run pot");

    assert_eq!(out.status.code(), Some(2), "pull: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("repo 'rig' has an invalid ref"), "{stderr}");
    assert!(stderr.contains("--upload-pack"), "{stderr}");
    assert!(
        git_calls(&stack).is_empty(),
        "a bad ref reached git: {:?}",
        git_calls(&stack)
    );
}

#[test]
fn a_whitespace_ref_is_refused_before_git_runs() {
    let stack = Stack::with_manifest(
        r#"
[stack]
default_branch = "main"

[repos.rig]
url = "git@example.com:rig.git"
ref = "main extra"

[profiles.chat]
repos = ["rig"]
devenv_dir = "profiles/chat"
"#,
    );

    let out = stack.pot(&["pull", "chat"]).output().expect("run pot");

    assert_eq!(out.status.code(), Some(2), "pull: {:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("repo 'rig' has an invalid ref"), "{stderr}");
    assert!(git_calls(&stack).is_empty());
}

#[test]
fn a_ref_that_names_a_non_default_branch_moves_that_branch() {
    let stack = Stack::with_manifest(
        r#"
[stack]
default_branch = "main"

[repos.rig]
url = "git@example.com:rig.git"
ref = "trunk"

[profiles.chat]
repos = ["rig"]
devenv_dir = "profiles/chat"
"#,
    );
    stack.thread("chat", &["rig"]);
    stack.project("chat", "chat");
    let fixtures = stack.git_fixtures(&[("rig", "head", "trunk\n")]);

    let out = stack
        .pot(&["pull", "chat"])
        .env("GIT_FIXTURES_DIR", &fixtures)
        .output()
        .expect("run pot");

    assert!(
        out.status.success(),
        "pull: {:?}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let calls = git_calls(&stack);
    assert!(
        calls
            .iter()
            .any(|argv| argv.iter().any(|arg| arg == "fetch")
                && argv.iter().any(|arg| arg == "trunk")),
        "{calls:?}"
    );
    assert!(
        calls
            .iter()
            .any(|argv| argv.iter().any(|arg| arg == "rebase")
                && argv.iter().any(|arg| arg == "trunk")),
        "{calls:?}"
    );
}
