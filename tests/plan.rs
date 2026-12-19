use std::path::{Path, PathBuf};

use pot::config::Manifest;
use pot::layout::Root;
use pot::plan::{default_branch, thread_plan, Worktree};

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
        path: PathBuf::from("/r.threads/t1/repos/ui"),
        base: "main".to_string(),
    }
}

fn sample_plan() -> pot::plan::ThreadPlan {
    pot::plan::ThreadPlan {
        thread: "t1".to_string(),
        root: PathBuf::from("/r.threads/t1"),
        primary: false,
        branch: "stack/t1".to_string(),
        devenv_dir: PathBuf::from("/r.threads/t1/envs/chat"),
        project_dir: PathBuf::from("/r.threads/t1/.pot"),
        seed: None,
        copy_exclude: Vec::new(),
        worktrees: vec![
            Worktree {
                repo: "rig".to_string(),
                clone: PathBuf::from("/r/repos/rig"),
                path: PathBuf::from("/r.threads/t1/repos/rig"),
                base: "main".to_string(),
            },
            ui_worktree(),
        ],
    }
}

#[test]
fn worktree_add_argv_creates_the_branch_from_the_base() {
    let argv = pot::git::worktree_add_argv(
        "git",
        Path::new("/r/repos/ui"),
        Path::new("/r.threads/t1/repos/ui"),
        "stack/t1",
        "refs/heads/main",
        true,
    );

    assert_eq!(
        argv,
        vec![
            "git",
            "-C",
            "/r/repos/ui",
            "worktree",
            "add",
            "-b",
            "stack/t1",
            "/r.threads/t1/repos/ui",
            "refs/heads/main",
        ]
    );
}

#[test]
fn worktree_add_argv_checks_out_an_existing_branch() {
    let argv = pot::git::worktree_add_argv(
        "git",
        Path::new("/r/repos/ui"),
        Path::new("/r.threads/t1/repos/ui"),
        "stack/t1",
        "refs/heads/main",
        false,
    );

    assert_eq!(
        argv,
        vec![
            "git",
            "-C",
            "/r/repos/ui",
            "worktree",
            "add",
            "/r.threads/t1/repos/ui",
            "stack/t1",
        ]
    );
}

#[test]
fn remove_and_delete_argv_force_the_worktree_and_the_branch() {
    let clone = Path::new("/r/repos/ui");

    assert_eq!(
        pot::git::worktree_remove_argv("git", clone, Path::new("/r.threads/t1/repos/ui")),
        vec![
            "git",
            "-C",
            "/r/repos/ui",
            "worktree",
            "remove",
            "--force",
            "/r.threads/t1/repos/ui",
        ]
    );
    assert_eq!(
        pot::git::branch_delete_argv("git", clone, "stack/t1"),
        vec!["git", "-C", "/r/repos/ui", "branch", "-D", "--", "stack/t1"]
    );
    assert_eq!(
        pot::git::worktree_prune_argv("git", clone),
        vec!["git", "-C", "/r/repos/ui", "worktree", "prune"]
    );
}

#[test]
fn inspection_argv_is_machine_readable() {
    let clone = Path::new("/r/repos/ui");

    assert_eq!(
        pot::git::worktree_list_argv("git", clone),
        vec![
            "git",
            "-C",
            "/r/repos/ui",
            "worktree",
            "list",
            "--porcelain",
            "-z"
        ]
    );
    assert_eq!(
        pot::git::status_argv("git", Path::new("/r.threads/t1/repos/ui")),
        vec![
            "git",
            "-C",
            "/r.threads/t1/repos/ui",
            "status",
            "--porcelain=v2",
            "-z",
            "--untracked-files=normal",
            "--ignore-submodules=none",
        ]
    );
    assert_eq!(
        pot::git::merge_tree_argv("git", clone, "refs/heads/main", "abc"),
        vec![
            "git",
            "-C",
            "/r/repos/ui",
            "merge-tree",
            "--write-tree",
            "refs/heads/main",
            "abc",
        ]
    );
}

#[test]
fn up_argv_overrides_every_repo_then_runs_up() {
    let inputs = ["nixpkgs", "rig", "ui"].map(String::from).into();
    let argv = pot::argv::up_argv("devenv", &sample_plan(), &inputs);

    assert_eq!(
        argv,
        vec![
            "devenv",
            "--from",
            "path:/r.threads/t1/envs/chat",
            "-o",
            "rig",
            "path:/r.threads/t1/repos/rig",
            "-o",
            "ui",
            "path:/r.threads/t1/repos/ui",
            "up",
        ]
    );
}

#[test]
fn up_argv_skips_repos_devenv_yaml_does_not_declare() {
    let inputs = ["ui"].map(String::from).into();
    let argv = pot::argv::up_argv("devenv", &sample_plan(), &inputs);

    assert_eq!(
        argv,
        vec![
            "devenv",
            "--from",
            "path:/r.threads/t1/envs/chat",
            "-o",
            "ui",
            "path:/r.threads/t1/repos/ui",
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

fn thread_root(name: &str, path: &Path) -> Root {
    Root {
        name: name.to_string(),
        path: path.to_path_buf(),
        primary: false,
        branch: Some(format!("stack/{name}")),
    }
}

fn primary_root(m: &Manifest) -> Root {
    Root {
        name: "stack".to_string(),
        path: m.root.clone(),
        primary: true,
        branch: Some("main".to_string()),
    }
}

#[test]
fn a_thread_root_holds_each_worktree_at_the_clone_path_inside_it() {
    let m = fixture();
    let root = thread_root("t1", Path::new("/elsewhere/t1"));
    let plan = thread_plan(&m, "chat", &root, "stack/t1", None).expect("plan resolves");

    assert_eq!(plan.thread, "t1");
    assert_eq!(plan.branch, "stack/t1");
    assert!(!plan.primary);
    assert_eq!(plan.devenv_dir, m.root.join("envs/chat"));
    assert_eq!(plan.project_dir, Path::new("/elsewhere/t1/.pot"));

    let names: Vec<&str> = plan.worktrees.iter().map(|w| w.repo.as_str()).collect();
    assert_eq!(names, vec!["rig", "ui"]);

    assert_eq!(plan.worktrees[0].clone, m.root.join("clones/rig"));
    assert_eq!(
        plan.worktrees[0].path,
        Path::new("/elsewhere/t1/clones/rig")
    );
    assert_eq!(plan.worktrees[1].clone, m.root.join("repos/ui"));
    assert_eq!(plan.worktrees[1].path, Path::new("/elsewhere/t1/repos/ui"));
}

#[test]
fn canonical_clones_resolve_to_the_primary_checkout() {
    let m = fixture().with_primary(Path::new("/primary"));
    let root = thread_root("t1", Path::new("/elsewhere/t1"));
    let plan = thread_plan(&m, "chat", &root, "stack/t1", None).expect("plan resolves");

    assert_eq!(plan.worktrees[0].clone, Path::new("/primary/clones/rig"));
    assert_eq!(plan.worktrees[1].clone, Path::new("/primary/repos/ui"));
}

#[test]
fn threads_dir_defaults_to_the_xdg_data_dir() {
    use pot::config::default_threads_dir;
    use std::ffi::OsStr;
    let primary = Path::new("/home/me/stack");

    assert_eq!(
        default_threads_dir(
            primary,
            Some(OsStr::new("/data")),
            Some(OsStr::new("/home/me"))
        ),
        Path::new("/data/slopkit/pot/stack"),
        "XDG_DATA_HOME wins"
    );
    assert_eq!(
        default_threads_dir(primary, None, Some(OsStr::new("/home/me"))),
        Path::new("/home/me/.local/share/slopkit/pot/stack"),
        "unset XDG_DATA_HOME means ~/.local/share"
    );
    assert_eq!(
        default_threads_dir(
            primary,
            Some(OsStr::new("rel/data")),
            Some(OsStr::new("/home/me"))
        ),
        Path::new("/home/me/.local/share/slopkit/pot/stack"),
        "a relative XDG_DATA_HOME is ignored"
    );
    assert_eq!(
        default_threads_dir(primary, Some(OsStr::new("")), None),
        Path::new("/home/me/stack.threads"),
        "no data directory falls back beside the stack"
    );
}

#[test]
fn the_primary_checkout_works_in_the_canonical_clones() {
    let m = fixture();
    let root = primary_root(&m);
    let plan = thread_plan(&m, "chat", &root, "stack/stack", None).expect("plan resolves");

    assert!(plan.primary);
    assert_eq!(plan.project_dir, m.root.join(".pot"));
    for worktree in &plan.worktrees {
        assert_eq!(worktree.path, worktree.clone);
    }
}

#[test]
fn the_default_branch_follows_the_checkout() {
    let mut root = thread_root("t1", Path::new("/t/t1"));
    assert_eq!(default_branch(&root, "main"), "stack/t1");

    root.branch = Some("wito/feature".to_string());
    assert_eq!(default_branch(&root, "main"), "wito/feature");

    root.branch = Some("main".to_string());
    assert_eq!(default_branch(&root, "main"), "stack/t1");

    root.branch = None;
    assert_eq!(default_branch(&root, "main"), "stack/t1");

    let m = fixture();
    assert_eq!(default_branch(&primary_root(&m), "main"), "stack/stack");
}

#[test]
fn base_defaults_to_each_repo_ref_and_explicit_base_wins() {
    let m = fixture();
    let root = thread_root("t1", Path::new("/t/t1"));
    let plan = thread_plan(&m, "chat", &root, "stack/t1", None).expect("plan resolves");
    let bases: Vec<&str> = plan.worktrees.iter().map(|w| w.base.as_str()).collect();
    assert_eq!(bases, vec!["develop", "main"]);

    let overridden =
        thread_plan(&m, "chat", &root, "stack/t1", Some("release/1")).expect("plan resolves");
    let bases: Vec<&str> = overridden
        .worktrees
        .iter()
        .map(|w| w.base.as_str())
        .collect();
    assert_eq!(bases, vec!["release/1", "release/1"]);
}

#[test]
fn threads_dir_resolves_against_the_primary_checkout() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(
        dir.path().join("pot.toml"),
        "[stack]\ndefault_branch = \"main\"\nthreads_dir = \"../work/threads\"\n",
    )
    .expect("write manifest");
    let m = Manifest::load(dir.path())
        .expect("manifest parses")
        .with_primary(Path::new("/home/me/stack"));
    assert_eq!(m.threads_dir(), Path::new("/home/me/work/threads"));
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
    let root = thread_root("t1", Path::new("/t/t1"));
    let plan = thread_plan(&m, "chat", &root, "stack/t1", None).expect("plan");

    assert_eq!(plan.seed.as_deref(), Some("cache"));
}

#[test]
fn a_thread_cannot_seed_itself() {
    let (_dir, m) = manifest_with("chat");
    let root = thread_root("cache", Path::new("/t/cache"));
    let err = thread_plan(&m, "chat", &root, "stack/cache", None).expect_err("self seed");

    assert!(
        err.to_string()
            .contains("cannot be its own copy_ignored_from seed"),
        "err: {err}"
    );
}

#[test]
fn twig_new_argv_creates_a_branch_and_worktree() {
    let argv = pot::argv::twig_new_argv(
        &["git-twig".to_string()],
        &ui_worktree(),
        "stack/t1",
        "main",
        true,
    );

    assert_eq!(
        argv,
        vec![
            "git-twig",
            "new",
            "-b",
            "stack/t1",
            "/r.threads/t1/repos/ui",
            "main",
        ]
    );
}

#[test]
fn twig_new_argv_resumes_an_existing_branch() {
    let argv = pot::argv::twig_new_argv(
        &["git-twig".to_string()],
        &ui_worktree(),
        "stack/t1",
        "main",
        false,
    );

    assert_eq!(
        argv,
        vec!["git-twig", "new", "/r.threads/t1/repos/ui", "stack/t1"]
    );
}
