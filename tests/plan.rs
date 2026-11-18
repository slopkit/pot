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
        project_dir: PathBuf::from("/r/.pot/threads/t1"),
        seed: None,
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
    let argv = pot::argv::switch_argv("wt", &ui_worktree(), "stack/t1", "main", true);

    assert_eq!(
        argv,
        vec![
            "wt",
            "-C",
            "/r/repos/ui",
            "--config-set",
            "worktree-path = \"/r/threads/t1/ui\"",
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
}

#[test]
fn switch_argv_resumes_an_existing_branch_without_create() {
    let argv = pot::argv::switch_argv("wt", &ui_worktree(), "stack/t1", "main", false);

    assert_eq!(
        argv,
        vec![
            "wt",
            "-C",
            "/r/repos/ui",
            "--config-set",
            "worktree-path = \"/r/threads/t1/ui\"",
            "switch",
            "stack/t1",
            "--no-cd",
            "--no-hooks",
            "--yes",
            "--format=json",
        ]
    );
}

#[test]
fn remove_argv_forces_branch_and_worktree_removal() {
    let argv = pot::argv::remove_argv_for("wt", Path::new("/r/repos/ui"), "stack/t1");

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
            "--foreground",
            "--no-hooks",
            "--yes",
        ]
    );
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

    let without_branches = pot::argv::list_argv("wt", clone, false);
    assert_eq!(
        without_branches,
        vec!["wt", "-C", "/r/repos/ui", "list", "--format=json"]
    );
}

#[test]
fn up_argv_overrides_every_repo_then_runs_up() {
    let argv = pot::argv::up_argv("devenv", &sample_plan());

    assert_eq!(
        argv,
        vec![
            "devenv",
            "--from",
            "path:/r/envs/chat",
            "-o",
            "rig",
            "path:/r/threads/t1/rig",
            "-o",
            "ui",
            "path:/r/threads/t1/ui",
            "up",
        ]
    );
}

#[test]
fn down_sources_the_profile_and_test_is_bare() {
    let down = pot::argv::down_argv("devenv", Path::new("/r/envs/chat"));
    assert_eq!(down, vec!["devenv", "--from", "path:/r/envs/chat", "down"]);

    let test = pot::argv::test_argv("devenv");
    assert_eq!(test, vec!["devenv", "test"]);
}

#[test]
fn defaults_thread_to_profile_branch_and_worktree_paths() {
    let m = fixture();
    let plan = thread_plan(&m, "chat", None, None, None).expect("plan resolves");

    assert_eq!(plan.thread, "chat");
    assert_eq!(plan.branch, "stack/chat");
    assert_eq!(plan.devenv_dir, m.root.join("envs/chat"));
    assert_eq!(plan.project_dir, m.root.join(".pot/threads/chat"));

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
    assert_eq!(plan.project_dir, m.root.join(".pot/threads/t1"));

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

fn manifest_with(profile: &str) -> (tempfile::TempDir, Manifest) {
    let dir = tempfile::tempdir().expect("tempdir");
    let text = format!(
        r#"
[stack]
default_branch = "main"

[repos.rig]
url = "git@example.com:rig.git"

[profiles.{profile}]
repos = ["rig"]
copy_ignored_from = "cache"
"#
    );
    std::fs::write(dir.path().join("pot.toml"), text).expect("write manifest");
    let m = Manifest::load(dir.path()).expect("manifest parses");
    (dir, m)
}

#[test]
fn copy_ignored_from_becomes_the_plan_seed() {
    let (_dir, m) = manifest_with("chat");
    let plan = thread_plan(&m, "chat", Some("t1"), None, None).expect("plan");

    assert_eq!(plan.seed.as_deref(), Some("cache"));
}

#[test]
fn a_thread_cannot_seed_itself() {
    let (_dir, m) = manifest_with("chat");
    let err = thread_plan(&m, "chat", Some("cache"), None, None).expect_err("self seed");

    assert!(
        err.to_string()
            .contains("cannot be its own copy_ignored_from seed"),
        "err: {err}"
    );
}

#[test]
fn copy_ignored_argv_names_both_branches() {
    let argv =
        pot::argv::copy_ignored_argv("wt", Path::new("/r/repos/rig"), "stack/cache", "stack/t1");

    assert_eq!(
        argv,
        vec![
            "wt",
            "-C",
            "/r/repos/rig",
            "step",
            "copy-ignored",
            "--from",
            "stack/cache",
            "--to",
            "stack/t1",
        ]
    );
}

#[test]
fn twig_new_argv_creates_a_branch_and_worktree() {
    let argv = pot::argv::twig_new_argv("git-twig", &ui_worktree(), "stack/t1", true);

    assert_eq!(
        argv,
        vec![
            "git-twig",
            "new",
            "-b",
            "stack/t1",
            "/r/threads/t1/ui",
            "main",
        ]
    );
}

#[test]
fn twig_new_argv_resumes_an_existing_branch() {
    let argv = pot::argv::twig_new_argv("git-twig", &ui_worktree(), "stack/t1", false);

    assert_eq!(
        argv,
        vec!["git-twig", "new", "/r/threads/t1/ui", "stack/t1"]
    );
}
