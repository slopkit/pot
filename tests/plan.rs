use std::path::{Path, PathBuf};

use pot::config::Manifest;
use pot::plan::{thread_plan, Worktree};

fn fixture_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn fixture() -> Manifest {
    Manifest::load(&fixture_root()).expect("fixture parses")
}

fn ui_worktree() -> Worktree {
    Worktree {
        repo: "ui".to_string(),
        clone: PathBuf::from("/r/repos/ui"),
        path: PathBuf::from("/r/threads/t1/ui"),
        base: "main".to_string(),
    }
}

fn sample_plan() -> pot::plan::ThreadPlan {
    pot::plan::ThreadPlan {
        thread: "t1".to_string(),
        branch: "stack/t1".to_string(),
        devenv_dir: PathBuf::from("/r/envs/chat"),
        worktrees: vec![
            Worktree {
                repo: "rig".to_string(),
                clone: PathBuf::from("/r/repos/rig"),
                path: PathBuf::from("/r/threads/t1/rig"),
                base: "main".to_string(),
            },
            ui_worktree(),
        ],
    }
}

#[test]
fn switch_argv_creates_the_branch_with_base() {
    let root = Path::new("/r");
    let argv = pot::argv::switch_argv("wt", root, &ui_worktree(), "stack/t1", "main", true);

    assert_eq!(
        argv,
        vec![
            "wt",
            "-C",
            "/r/repos/ui",
            "--config-set",
            "worktree-path = \"/r/threads/t1/{{ repo }}\"",
            "switch",
            "--create",
            "stack/t1",
            "--base",
            "main",
            "--no-cd",
            "--no-hooks",
            "--yes",
            "--format=json",
        ]
    );
    assert_eq!(argv.len(), 14);
}

#[test]
fn switch_argv_resumes_an_existing_branch_without_create() {
    let root = Path::new("/r");
    let argv = pot::argv::switch_argv("wt", root, &ui_worktree(), "stack/t1", "main", false);

    assert_eq!(
        argv,
        vec![
            "wt",
            "-C",
            "/r/repos/ui",
            "--config-set",
            "worktree-path = \"/r/threads/t1/{{ repo }}\"",
            "switch",
            "stack/t1",
            "--no-cd",
            "--no-hooks",
            "--yes",
            "--format=json",
        ]
    );
    assert_eq!(argv.len(), 11);
}

#[test]
fn remove_argv_forces_branch_and_worktree_removal() {
    let argv = pot::argv::remove_argv("wt", &ui_worktree(), "stack/t1");

    assert_eq!(
        argv,
        vec![
            "wt",
            "-C",
            "/r/repos/ui",
            "remove",
            "stack/t1",
            "--force",
            "--force-delete",
            "--yes",
        ]
    );
    assert_eq!(argv.len(), 8);
}

#[test]
fn list_argv_asks_for_json_and_optionally_branches() {
    let clone = Path::new("/r/repos/ui");

    let with_branches = pot::argv::list_argv("wt", clone, true);
    assert_eq!(
        with_branches,
        vec![
            "wt",
            "-C",
            "/r/repos/ui",
            "list",
            "--format=json",
            "--branches",
        ]
    );
    assert_eq!(with_branches.len(), 6);

    let without_branches = pot::argv::list_argv("wt", clone, false);
    assert_eq!(
        without_branches,
        vec!["wt", "-C", "/r/repos/ui", "list", "--format=json"]
    );
    assert_eq!(without_branches.len(), 5);
}

#[test]
fn up_argv_overrides_every_repo_then_runs_up() {
    let argv = pot::argv::up_argv("devenv", &sample_plan());

    assert_eq!(
        argv,
        vec![
            "devenv",
            "-o",
            "rig",
            "path:/r/threads/t1/rig",
            "-o",
            "ui",
            "path:/r/threads/t1/ui",
            "up",
        ]
    );
    assert_eq!(argv.len(), 8);
}

#[test]
fn down_and_test_argv_are_the_bare_devenv_commands() {
    let down = pot::argv::down_argv("devenv");
    assert_eq!(down, vec!["devenv", "down"]);
    assert_eq!(down.len(), 2);

    let test = pot::argv::test_argv("devenv");
    assert_eq!(test, vec!["devenv", "test"]);
    assert_eq!(test.len(), 2);
}

#[test]
fn defaults_thread_to_profile_branch_and_worktree_paths() {
    let m = fixture();
    let plan = thread_plan(&m, "chat", None, None, None).expect("plan resolves");

    assert_eq!(plan.thread, "chat");
    assert_eq!(plan.branch, "stack/chat");
    assert_eq!(plan.devenv_dir, m.root.join("envs/chat"));

    let names: Vec<&str> = plan.worktrees.iter().map(|w| w.repo.as_str()).collect();
    assert_eq!(names, vec!["rig", "ui"]);
    assert_eq!(plan.worktrees.len(), 2);

    assert_eq!(plan.worktrees[0].clone, m.root.join("clones/rig"));
    assert_eq!(plan.worktrees[0].path, m.root.join("threads/chat/rig"));
    assert_eq!(plan.worktrees[1].clone, m.root.join("repos/ui"));
    assert_eq!(plan.worktrees[1].path, m.root.join("threads/chat/ui"));
}

#[test]
fn explicit_thread_changes_branch_and_worktree_paths() {
    let m = fixture();
    let plan = thread_plan(&m, "chat", Some("t1"), None, None).expect("plan resolves");

    assert_eq!(plan.thread, "t1");
    assert_eq!(plan.branch, "stack/t1");
    assert_eq!(plan.devenv_dir, m.root.join("envs/chat"));

    let paths: Vec<&Path> = plan.worktrees.iter().map(|w| w.path.as_path()).collect();
    assert_eq!(
        paths,
        vec![
            m.root.join("threads/t1/rig").as_path(),
            m.root.join("threads/t1/ui").as_path(),
        ]
    );
    assert_eq!(plan.worktrees.len(), 2);
}

#[test]
fn explicit_branch_wins_over_the_default() {
    let m = fixture();
    let plan = thread_plan(&m, "chat", Some("t1"), Some("feat/x"), None).expect("plan resolves");
    assert_eq!(plan.thread, "t1");
    assert_eq!(plan.branch, "feat/x");
    assert_eq!(plan.worktrees[0].path, m.root.join("threads/t1/rig"));

    let named = thread_plan(&m, "chat", None, Some("feat/x"), None).expect("plan resolves");
    assert_eq!(named.thread, "chat");
    assert_eq!(named.branch, "feat/x");
}

#[test]
fn base_defaults_to_each_repo_ref_and_explicit_base_wins() {
    let m = fixture();
    let plan = thread_plan(&m, "chat", None, None, None).expect("plan resolves");
    let bases: Vec<&str> = plan.worktrees.iter().map(|w| w.base.as_str()).collect();
    assert_eq!(bases, vec!["develop", "main"]);

    let overridden = thread_plan(&m, "chat", None, None, Some("release/1")).expect("plan resolves");
    let bases: Vec<&str> = overridden
        .worktrees
        .iter()
        .map(|w| w.base.as_str())
        .collect();
    assert_eq!(bases, vec!["release/1", "release/1"]);
}
