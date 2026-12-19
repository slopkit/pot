mod helpers;

use helpers::Stack;
use pot::exec::shell_join;

fn line(argv: &[String]) -> String {
    shell_join(argv)
}

fn stdout(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// `git -C <clone> worktree add -b <branch> <path> <base>`
fn add_new(stack: &Stack, repo: &str, thread: &str, branch: &str, base: &str) -> String {
    line(&[
        "git".to_string(),
        "-C".to_string(),
        stack.clone_dir(repo).display().to_string(),
        "worktree".to_string(),
        "add".to_string(),
        "-b".to_string(),
        branch.to_string(),
        stack.worktree(thread, repo).display().to_string(),
        base.to_string(),
    ])
}

/// `git -C <stack> worktree add -b stack/<thread> <threads_dir>/<thread> HEAD`
fn add_root(stack: &Stack, thread: &str) -> String {
    line(&[
        "git".to_string(),
        "-C".to_string(),
        stack.root().display().to_string(),
        "worktree".to_string(),
        "add".to_string(),
        "-b".to_string(),
        format!("stack/{thread}"),
        stack.thread_root(thread).display().to_string(),
        "HEAD".to_string(),
    ])
}

/// The devenv line `pot up` ends with for the default two-repo profile.
fn devenv_line(stack: &Stack, thread: &str) -> String {
    line(&[
        stack.devenv.display().to_string(),
        "--from".to_string(),
        format!(
            "path:{}",
            stack.thread_root(thread).join("profiles/chat").display()
        ),
        "-o".to_string(),
        "rig".to_string(),
        format!("path:{}", stack.worktree(thread, "rig").display()),
        "-o".to_string(),
        "ui".to_string(),
        format!("path:{}", stack.worktree(thread, "ui").display()),
        "up".to_string(),
    ])
}

/// The branch checked out in a worktree.
fn branch_of(stack: &Stack, path: &std::path::Path) -> String {
    stack.git(path, &["rev-parse", "--abbrev-ref", "HEAD"])
}

#[test]
fn dry_run_prints_the_create_commands_and_creates_nothing() {
    let stack = Stack::real();

    let out = stack
        .pot(&["up", "chat", "--thread", "chat", "--dry-run"])
        .output()
        .expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    let expected = vec![
        add_root(&stack, "chat"),
        add_new(&stack, "rig", "chat", "stack/chat", "refs/heads/main"),
        add_new(&stack, "ui", "chat", "stack/chat", "refs/heads/main"),
        devenv_line(&stack, "chat"),
    ];
    let printed: Vec<String> = stdout(&out).lines().map(str::to_string).collect();
    assert_eq!(printed, expected);
    assert!(
        !stack.thread_root("chat").exists(),
        "dry run created the thread's checkout"
    );
    assert!(
        stack.calls().is_empty(),
        "dry run ran devenv: {:?}",
        stack.calls()
    );
    assert!(
        !stack.root().join(".pot/profile").exists(),
        "dry run wrote a profile marker"
    );
}

#[test]
fn up_creates_each_worktree_on_the_thread_branch_then_execs_devenv() {
    let stack = Stack::real();

    let out = stack
        .pot(&["up", "chat", "--thread", "chat"])
        .output()
        .expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    for repo in ["rig", "ui"] {
        let path = stack.worktree("chat", repo);
        assert!(
            path.join("README").is_file(),
            "{} has no checkout",
            path.display()
        );
        assert_eq!(branch_of(&stack, &path), "stack/chat");
        assert!(
            stdout(&out).contains(&format!("{repo} -> {}", path.display())),
            "stdout:\n{}",
            stdout(&out)
        );
    }
    let calls = stack.calls();
    assert_eq!(calls.len(), 1, "only devenv is faked: {calls:?}");
    assert_eq!(line(&calls[0].argv), devenv_line(&stack, "chat"));
    assert_eq!(
        calls[0].cwd,
        stack.thread_root("chat").join(".pot").display().to_string()
    );
    assert_eq!(
        std::fs::read_to_string(stack.thread_root("chat").join(".pot/profile"))
            .expect("read marker"),
        "chat\n"
    );
    assert_eq!(
        branch_of(&stack, &stack.thread_root("chat")),
        "stack/chat",
        "the thread's checkout of the stack is on its own branch"
    );

    let err = stderr(&out);
    assert!(err.contains("pot: [1/4] thread \"chat\""), "{err}");
    assert!(err.contains("pot: [2/4] repo rig"), "{err}");
    assert!(
        err.contains("repo rig: creating stack/chat from main"),
        "{err}"
    );
    assert!(err.contains("pot:   $ git -C "), "{err}");
}

#[test]
fn a_repo_devenv_yaml_does_not_declare_gets_a_worktree_but_no_override() {
    let stack = Stack::real();
    let yaml = stack.root().join("profiles/chat/devenv.yaml");
    std::fs::write(
        &yaml,
        "inputs:\n  nixpkgs:\n    url: github:cachix/devenv-nixpkgs/rolling\n  ui:\n    url: path:../../repos/ui\n    flake: false\n",
    )
    .expect("write devenv.yaml");
    stack.git(
        stack.root(),
        &["commit", "-q", "-am", "rig is not an input"],
    );

    let out = stack
        .pot(&["up", "chat", "--thread", "chat"])
        .output()
        .expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    assert!(stack.worktree("chat", "rig").join("README").is_file());
    let calls = stack.calls();
    assert_eq!(
        line(&calls[0].argv),
        line(&[
            stack.devenv.display().to_string(),
            "--from".to_string(),
            format!(
                "path:{}",
                stack.thread_root("chat").join("profiles/chat").display()
            ),
            "-o".to_string(),
            "ui".to_string(),
            format!("path:{}", stack.worktree("chat", "ui").display()),
            "up".to_string(),
        ])
    );
    let err = stderr(&out);
    assert!(
        err.contains("not a devenv.yaml input, so devenv does not see it: rig"),
        "{err}"
    );
}

#[test]
fn up_resumes_existing_worktrees_without_creating_anything() {
    let stack = Stack::real();
    let first = stack
        .pot(&["up", "chat", "--thread", "chat"])
        .output()
        .expect("run pot");
    assert!(first.status.success(), "stderr:\n{}", stderr(&first));
    let marker = stack.worktree("chat", "rig").join("keep.txt");
    std::fs::write(&marker, "local work\n").expect("write marker");

    let out = stack
        .pot(&["up", "chat", "--thread", "chat"])
        .output()
        .expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    assert!(marker.is_file(), "resume replaced the worktree");
    assert!(
        stderr(&out).contains("repo rig: resuming stack/chat"),
        "{}",
        stderr(&out)
    );
    assert!(!stderr(&out).contains("worktree add"), "{}", stderr(&out));
    assert!(
        stdout(&out).contains(&format!(
            "rig -> {}",
            stack.worktree("chat", "rig").display()
        )),
        "stdout:\n{}",
        stdout(&out)
    );
}

#[test]
fn up_checks_out_an_existing_branch_into_a_new_worktree() {
    let stack = Stack::real();
    for repo in ["rig", "ui"] {
        stack.git(&stack.clone_dir(repo), &["branch", "stack/chat", "main"]);
    }

    let dry = stack
        .pot(&["up", "chat", "--thread", "chat", "--dry-run"])
        .output()
        .expect("run pot");
    assert!(dry.status.success(), "stderr:\n{}", stderr(&dry));
    let expected = line(&[
        "git".to_string(),
        "-C".to_string(),
        stack.clone_dir("rig").display().to_string(),
        "worktree".to_string(),
        "add".to_string(),
        stack.worktree("chat", "rig").display().to_string(),
        "stack/chat".to_string(),
    ]);
    assert!(
        stdout(&dry).lines().any(|l| l == expected),
        "stdout:\n{}",
        stdout(&dry)
    );

    let out = stack
        .pot(&["up", "chat", "--thread", "chat"])
        .output()
        .expect("run pot");
    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    assert_eq!(
        branch_of(&stack, &stack.worktree("chat", "rig")),
        "stack/chat"
    );
    assert!(
        stderr(&out).contains("repo rig: checking out stack/chat"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn branch_and_base_flags_reach_the_worktree_add() {
    let stack = Stack::real();
    for repo in ["rig", "ui"] {
        stack.git(&stack.clone_dir(repo), &["branch", "release/1", "main"]);
    }

    let out = stack
        .pot(&[
            "up",
            "chat",
            "--thread",
            "chat",
            "--branch",
            "feat/x",
            "--base",
            "release/1",
            "--dry-run",
        ])
        .output()
        .expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    let printed = stdout(&out);
    assert!(
        printed
            .lines()
            .any(|l| l == add_new(&stack, "rig", "chat", "feat/x", "refs/heads/release/1")),
        "stdout:\n{printed}"
    );
}

#[test]
fn a_base_only_on_origin_resolves_to_the_remote_tracking_branch() {
    let stack = Stack::real_with_manifest(ONE_REPO);
    let clone = stack.clone_dir("rig");
    let head = stack.git(&clone, &["rev-parse", "HEAD"]);
    stack.git(
        &clone,
        &["update-ref", "refs/remotes/origin/develop", &head],
    );

    let out = stack
        .pot(&[
            "up",
            "chat",
            "--thread",
            "chat",
            "--base",
            "develop",
            "--dry-run",
        ])
        .output()
        .expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    assert!(
        stdout(&out).contains("refs/remotes/origin/develop"),
        "stdout:\n{}",
        stdout(&out)
    );
}

#[test]
fn a_branch_checked_out_elsewhere_stops_the_run_and_names_the_path() {
    let stack = Stack::real();
    let clone = stack.clone_dir("rig");
    stack.git(&clone, &["checkout", "-q", "-b", "stack/chat"]);

    let out = stack
        .pot(&["up", "chat", "--thread", "chat"])
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "stderr:\n{}", stderr(&out));
    let err = stderr(&out);
    assert!(err.contains("already checked out at"), "{err}");
    assert!(err.contains(&clone.display().to_string()), "{err}");
    assert!(err.contains("materialized: none"), "{err}");
    assert!(
        !stack.worktree("chat", "rig").exists(),
        "a half worktree was left"
    );
    assert!(stack.calls().is_empty(), "devenv ran after a refusal");
}

#[test]
fn a_worktree_at_the_path_on_another_branch_stops_the_run() {
    let stack = Stack::real_with_manifest(ONE_REPO);
    stack.real_root("chat");
    let path = stack.worktree("chat", "rig");
    std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    stack.git(
        &stack.clone_dir("rig"),
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "other",
            &path.display().to_string(),
            "main",
        ],
    );

    let out = stack
        .pot(&["up", "chat", "--thread", "chat", "--branch", "stack/chat"])
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "stderr:\n{}", stderr(&out));
    let err = stderr(&out);
    assert!(
        err.contains("already a worktree on other, not stack/chat"),
        "{err}"
    );
    assert!(stack.calls().is_empty(), "devenv ran after a refusal");
}

#[test]
fn a_failing_second_repo_reports_what_was_materialized() {
    let stack = Stack::real();
    stack.real_root("chat");
    let ui = stack.worktree("chat", "ui");
    std::fs::create_dir_all(&ui).expect("mkdir");
    std::fs::write(ui.join("in-the-way"), "x").expect("write");

    let out = stack
        .pot(&["up", "chat", "--thread", "chat"])
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "stderr:\n{}", stderr(&out));
    let err = stderr(&out);
    assert!(
        err.contains(&format!(
            "materialized rig -> {}",
            stack.worktree("chat", "rig").display()
        )),
        "{err}"
    );
    assert!(err.contains("worktree add"), "{err}");
    assert!(stack.calls().is_empty(), "devenv ran after a failed create");
}

#[test]
fn up_through_a_symlinked_root_resumes_instead_of_recreating() {
    let stack = Stack::real();
    let link = stack.root().with_extension("link");
    std::os::unix::fs::symlink(stack.root(), &link).expect("symlink root");
    let first = stack
        .pot(&["up", "chat", "--thread", "chat"])
        .env("POT_ROOT", &link)
        .output()
        .expect("run pot");
    assert!(first.status.success(), "stderr:\n{}", stderr(&first));

    let out = stack
        .pot(&["up", "chat", "--thread", "chat"])
        .env("POT_ROOT", &link)
        .output()
        .expect("run pot");

    let _ = std::fs::remove_file(&link);
    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    assert!(
        stderr(&out).contains("repo rig: resuming stack/chat"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn dry_run_for_a_missing_clone_prints_the_clone_and_the_create_form() {
    let stack = Stack::real();
    std::fs::remove_dir_all(stack.clone_dir("ui")).expect("remove clone");

    let out = stack
        .pot(&["up", "chat", "--thread", "chat", "--dry-run"])
        .output()
        .expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    let printed = stdout(&out);
    assert!(
        printed
            .lines()
            .any(|l| l.starts_with("git clone git@example.com:ui.git ")),
        "stdout:\n{printed}"
    );
    assert!(
        printed
            .lines()
            .any(|l| l == add_new(&stack, "ui", "chat", "stack/chat", "main")),
        "stdout:\n{printed}"
    );
    assert!(!stack.clone_dir("ui").exists(), "dry run cloned");
}

const ONE_REPO: &str = r#"
[stack]
default_branch = "main"

[repos.rig]
url = "git@example.com:rig.git"

[profiles.chat]
repos = ["rig"]
"#;

const SEED_ONE: &str = r#"
[stack]
default_branch = "main"

[repos.rig]
url = "git@example.com:rig.git"

[profiles.chat]
repos = ["rig"]
devenv_dir = "profiles/chat"
copy_ignored_from = "cache"
"#;

/// A one-repo stack whose main ignores `ignore`, with a seed thread `cache`
/// that `fill` populates. Returns the stack and the seed worktree.
fn seeded(
    manifest: &str,
    ignore: &str,
    fill: impl FnOnce(&std::path::Path),
) -> (Stack, std::path::PathBuf) {
    let stack = Stack::real_with_manifest(manifest);
    stack.commit(&stack.clone_dir("rig"), ".gitignore", ignore, "ignore");
    stack.real_thread("cache", &["rig"]);
    let seed = stack.worktree("cache", "rig");
    fill(&seed);
    (stack, seed)
}

fn write(path: &std::path::Path, text: &str) {
    std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    std::fs::write(path, text).expect("write");
}

fn up_t1(stack: &Stack) -> std::process::Output {
    let out = stack
        .pot(&["up", "chat", "--thread", "t1"])
        .output()
        .expect("run pot");
    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    out
}

#[test]
fn seed_copies_ignored_files_and_folders_before_devenv_starts() {
    let (stack, _) = seeded(SEED_ONE, "node_modules/\n.env\n", |seed| {
        write(&seed.join("node_modules/react/index.js"), "react\n");
        write(&seed.join(".env"), "SECRET=1\n");
        write(&seed.join("notes.txt"), "untracked, not ignored\n");
    });

    let out = up_t1(&stack);

    let t1 = stack.worktree("t1", "rig");
    assert_eq!(
        std::fs::read_to_string(t1.join("node_modules/react/index.js")).unwrap(),
        "react\n"
    );
    assert_eq!(
        std::fs::read_to_string(t1.join(".env")).unwrap(),
        "SECRET=1\n"
    );
    assert!(
        !t1.join("notes.txt").exists(),
        "an untracked file is not ignored"
    );
    let err = stderr(&out);
    assert!(err.contains("repo rig: copied 2 file(s)"), "{err}");
    assert!(err.contains("seeding from thread \"cache\""), "{err}");
    assert_eq!(stack.calls().len(), 1, "devenv runs once, after the copy");
}

#[test]
fn copied_files_keep_their_modification_time_and_symlinks_stay_links() {
    let (stack, seed) = seeded(SEED_ONE, "build/\n", |seed| {
        write(&seed.join("build/out.o"), "object\n");
        std::os::unix::fs::symlink("out.o", seed.join("build/link")).expect("symlink");
    });
    let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    std::fs::File::options()
        .write(true)
        .open(seed.join("build/out.o"))
        .and_then(|f| f.set_modified(old))
        .expect("set mtime");

    up_t1(&stack);

    let t1 = stack.worktree("t1", "rig");
    let copied = std::fs::metadata(t1.join("build/out.o")).expect("copied file");
    assert_eq!(copied.modified().expect("mtime"), old);
    let link = std::fs::symlink_metadata(t1.join("build/link")).expect("link");
    assert!(link.file_type().is_symlink(), "the link was followed");
    assert_eq!(
        std::fs::read_link(t1.join("build/link")).unwrap(),
        std::path::Path::new("out.o")
    );
}

#[test]
fn existing_files_in_the_destination_are_kept() {
    let (stack, seed) = seeded(SEED_ONE, ".env\n", |seed| {
        write(&seed.join(".env"), "from seed\n")
    });
    up_t1(&stack);
    let t1 = stack.worktree("t1", "rig");
    std::fs::write(t1.join(".env"), "mine\n").expect("edit");
    std::fs::write(seed.join(".env"), "seed changed\n").expect("edit seed");

    let out = up_t1(&stack);

    assert_eq!(std::fs::read_to_string(t1.join(".env")).unwrap(), "mine\n");
    assert!(stderr(&out).contains("kept 1 existing"), "{}", stderr(&out));
}

#[test]
fn worktreeinclude_selects_only_named_paths_and_enters_named_folders() {
    let (stack, _) = seeded(
        SEED_ONE,
        "node_modules/\ntarget/\n.env*\n.worktreeinclude\n",
        |seed| {
            write(
                &seed.join(".worktreeinclude"),
                ".env*\n!.env.local\nnode_modules/.cache/\n**/x.json\n",
            );
            write(&seed.join(".env"), "a\n");
            write(&seed.join(".env.local"), "b\n");
            write(&seed.join("node_modules/.cache/hit"), "c\n");
            write(&seed.join("node_modules/react/index.js"), "d\n");
            write(&seed.join("target/x.json"), "e\n");
        },
    );

    up_t1(&stack);

    let t1 = stack.worktree("t1", "rig");
    assert!(t1.join(".env").is_file());
    assert!(!t1.join(".env.local").exists(), "negated");
    assert!(
        t1.join("node_modules/.cache/hit").is_file(),
        "named path inside an ignored folder"
    );
    assert!(!t1.join("node_modules/react").exists(), "not selected");
    assert!(
        !t1.join("target/x.json").exists(),
        "`**/x.json` does not enter a folder git ignores as a whole"
    );
}

#[test]
fn a_folder_no_line_reaches_is_never_read() {
    use std::os::unix::fs::PermissionsExt;
    let (stack, seed) = seeded(SEED_ONE, "secret/\n.env\n.worktreeinclude\n", |seed| {
        write(&seed.join(".worktreeinclude"), ".env\n");
        write(&seed.join(".env"), "a\n");
        write(&seed.join("secret/file"), "x\n");
    });
    std::fs::set_permissions(seed.join("secret"), std::fs::Permissions::from_mode(0o000))
        .expect("chmod");

    let out = up_t1(&stack);

    std::fs::set_permissions(seed.join("secret"), std::fs::Permissions::from_mode(0o755))
        .expect("chmod back");
    assert!(stack.worktree("t1", "rig").join(".env").is_file());
    assert!(!stderr(&out).contains("not copied"), "{}", stderr(&out));
}

#[test]
fn copy_exclude_vcs_folders_and_nested_worktrees_are_left_out() {
    let manifest = SEED_ONE.replace(
        "copy_ignored_from = \"cache\"",
        "copy_ignored_from = \"cache\"\ncopy_exclude = [\"target/\", \"*.log\"]",
    );
    let (stack, seed) = seeded(
        &manifest,
        "target/\nnode_modules/\n.jj/\n*.log\nnested/\n",
        |seed| {
            write(&seed.join("target/debug/big"), "x\n");
            write(&seed.join("node_modules/a.log"), "x\n");
            write(&seed.join("node_modules/a.js"), "x\n");
            write(&seed.join(".jj/repo/store"), "x\n");
        },
    );
    stack.git(
        &stack.clone_dir("rig"),
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "inner",
            &seed.join("nested/inner").display().to_string(),
            "main",
        ],
    );
    write(&seed.join("nested/inner/build.out"), "x\n");
    write(&seed.join("nested/keep.txt"), "x\n");

    up_t1(&stack);

    let t1 = stack.worktree("t1", "rig");
    assert!(!t1.join("target").exists(), "copy_exclude folder");
    assert!(
        !t1.join("node_modules/a.log").exists(),
        "copy_exclude pattern inside a folder"
    );
    assert!(t1.join("node_modules/a.js").is_file());
    assert!(!t1.join(".jj").exists(), "another VCS's folder");
    assert!(
        !t1.join("nested/inner").exists(),
        "a worktree nested in the seed"
    );
    assert!(t1.join("nested/keep.txt").is_file());
}

#[test]
fn the_copy_never_writes_through_a_symlinked_destination_folder() {
    let (stack, _) = seeded(SEED_ONE, "node_modules\n", |seed| {
        write(&seed.join("node_modules/pkg/index.js"), "x\n");
    });
    let outside = tempfile::tempdir().expect("tempdir");
    stack.real_root("t1");
    let t1 = stack.worktree("t1", "rig");
    std::fs::create_dir_all(t1.parent().unwrap()).expect("mkdir");
    stack.git(
        &stack.clone_dir("rig"),
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "stack/t1",
            &t1.display().to_string(),
            "main",
        ],
    );
    std::os::unix::fs::symlink(outside.path(), t1.join("node_modules")).expect("symlink");

    let out = up_t1(&stack);

    assert!(
        std::fs::read_dir(outside.path()).unwrap().next().is_none(),
        "wrote outside the destination"
    );
    assert!(
        stderr(&out).contains("is a symlink in the destination"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn a_seed_folder_that_is_not_a_worktree_is_a_warning() {
    let stack = Stack::real_with_manifest(SEED_ONE);
    stack.real_root("cache");
    write(&stack.worktree("cache", "rig").join(".env"), "x\n");

    let out = up_t1(&stack);

    assert!(
        stderr(&out).contains("is not a worktree of"),
        "{}",
        stderr(&out)
    );
    assert!(!stack.worktree("t1", "rig").join(".env").exists());
}

#[test]
fn a_missing_seed_worktree_is_a_warning_not_a_failure() {
    let stack = Stack::real_with_manifest(SEED_ONE);
    stack.real_root("cache");

    let out = up_t1(&stack);

    assert!(stderr(&out).contains("has no worktree"), "{}", stderr(&out));
    assert_eq!(stack.calls().len(), 1, "devenv still starts");
}

#[test]
fn a_missing_seed_thread_is_a_warning_not_a_failure() {
    let stack = Stack::real_with_manifest(SEED_ONE);

    let out = up_t1(&stack);

    assert!(
        stderr(&out).contains("no thread 'cache' to seed from"),
        "{}",
        stderr(&out)
    );
    assert_eq!(stack.calls().len(), 1, "devenv still starts");
}

#[test]
fn dry_run_prints_the_seed_copy_and_copies_nothing() {
    let (stack, seed) = seeded(SEED_ONE, ".env\n", |seed| write(&seed.join(".env"), "x\n"));

    let out = stack
        .pot(&["up", "chat", "--thread", "t1", "--dry-run"])
        .output()
        .expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    let expected = format!(
        "# copy ignored files from {} to {}",
        std::fs::canonicalize(&seed).unwrap().display(),
        stack.worktree("t1", "rig").display()
    );
    let printed = stdout(&out);
    assert!(
        printed
            .lines()
            .any(|l| l == expected || l.starts_with("# copy ignored files from ")),
        "stdout:\n{printed}"
    );
    assert!(!stack.worktree("t1", "rig").exists());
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
fn twig_backend_creates_worktrees_through_twig_from_the_clone() {
    let stack = Stack::real_with_manifest(TWIG_MANIFEST);

    let out = stack
        .pot(&["up", "chat", "--thread", "chat"])
        .output()
        .expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    let calls = stack.calls();
    let twigs: Vec<&helpers::Call> = calls.iter().filter(|call| is_twig(call)).collect();
    assert_eq!(twigs.len(), 2, "one twig call per repo: {calls:?}");
    for (call, repo) in twigs.iter().zip(["rig", "ui"]) {
        let path = stack.worktree("chat", repo);
        assert_eq!(
            call.argv[1..],
            [
                "new".to_string(),
                "-b".to_string(),
                "stack/chat".to_string(),
                path.display().to_string(),
                "refs/heads/main".to_string(),
            ]
        );
        assert_eq!(call.cwd, stack.clone_dir(repo).display().to_string());
    }
}

#[test]
fn twig_backend_dry_run_prints_the_twig_command() {
    let stack = Stack::real_with_manifest(TWIG_MANIFEST);
    let out = stack
        .pot(&["up", "chat", "--thread", "chat", "--dry-run"])
        .output()
        .expect("run pot");
    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    assert!(
        stdout(&out).contains("new -b stack/chat"),
        "stdout:\n{}",
        stdout(&out)
    );
    assert!(
        !stack.calls().iter().any(is_twig),
        "dry run must not create"
    );
}

#[test]
fn twig_backend_resumes_a_registered_worktree_without_calling_twig() {
    let stack = Stack::real_with_manifest(TWIG_MANIFEST);
    stack.real_thread("chat", &["rig", "ui"]);

    let out = stack
        .pot(&["up", "chat", "--thread", "chat"])
        .output()
        .expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    assert!(!stack.calls().iter().any(is_twig), "{:?}", stack.calls());
}

#[test]
fn quiet_suppresses_progress_but_keeps_the_dry_run_plan() {
    let stack = Stack::real();

    let out = stack
        .pot(&["up", "chat", "--thread", "chat", "--dry-run"])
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
fn down_runs_devenv_down_in_the_thread_project_and_keeps_worktrees() {
    let stack = Stack::new();
    let root = stack.thread_root("chat");
    let devenv = stack.devenv.display().to_string();
    stack.thread("chat", &["rig"]);
    stack.project("chat", "chat");

    let out = stack
        .pot(&["down", "chat", "--thread", "chat"])
        .output()
        .expect("run pot");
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
    assert_eq!(calls[0].cwd, root.join(".pot").display().to_string());
    assert!(
        stack.worktree("chat", "rig").is_dir(),
        "down removed a worktree"
    );
}

#[test]
fn down_from_a_worktree_stops_that_thread() {
    let stack = Stack::new();
    let root = stack.thread_root("t1");
    let devenv = stack.devenv.display().to_string();
    stack.thread("t1", &["web"]);
    stack.project("t1", "chat");

    let out = stack
        .pot(&["down", "chat"])
        .current_dir(stack.worktree("t1", "web"))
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
    assert_eq!(calls[0].cwd, root.join(".pot").display().to_string());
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
fn down_exits_1_when_the_child_fails() {
    let stack = Stack::new();
    stack.primary_project("chat");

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
    assert!(!root.join(".pot/profile").exists(), "up wrote the project");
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

#[test]
fn twig_backend_runs_the_linked_twig_through_pot_itself() {
    let stack = Stack::real_with_manifest(TWIG_MANIFEST);

    let out = stack
        .pot(&["up", "chat", "--thread", "chat", "--quiet"])
        .env_remove("POT_TWIG")
        .env("TWIG_TRACE", "1")
        .output()
        .expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    for repo in ["rig", "ui"] {
        let path = stack.worktree("chat", repo);
        assert!(
            path.join("README").is_file(),
            "{} has no checkout",
            path.display()
        );
        assert_eq!(branch_of(&stack, &path), "stack/chat");
    }
    let err = stderr(&out);
    assert!(
        !err.contains("git-twig:"),
        "twig output leaked past --quiet:\n{err}"
    );
    assert!(
        !err.contains("Preparing worktree"),
        "git output leaked:\n{err}"
    );
}

#[test]
fn pot_twig_is_git_twig() {
    let stack = Stack::real_with_manifest(ONE_REPO);
    let path = stack.root().join("by-hand");

    let out = stack
        .pot(&[
            "__twig",
            "new",
            "-b",
            "by-hand",
            &path.display().to_string(),
            "HEAD",
        ])
        .current_dir(stack.clone_dir("rig"))
        .output()
        .expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    assert_eq!(branch_of(&stack, &path), "by-hand");
}

#[test]
fn up_in_the_primary_checkout_switches_the_canonical_clones_to_its_thread() {
    let stack = Stack::real();

    let out = stack.pot(&["up", "chat"]).output().expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    for repo in ["rig", "ui"] {
        assert_eq!(branch_of(&stack, &stack.clone_dir(repo)), "stack/stack");
    }
    let calls = stack.calls();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(
        calls[0].cwd,
        stack.root().join(".pot").display().to_string()
    );
    assert!(
        calls[0]
            .argv
            .contains(&format!("path:{}", stack.clone_dir("rig").display())),
        "{calls:?}"
    );
    assert_eq!(
        std::fs::read_to_string(stack.root().join(".pot/profile")).expect("marker"),
        "chat\n"
    );
    assert!(
        !stack.threads_dir().exists(),
        "the primary thread made a checkout"
    );

    let again = stack.pot(&["up", "chat"]).output().expect("run pot");
    assert!(again.status.success(), "stderr:\n{}", stderr(&again));
    assert!(
        stderr(&again).contains("repo rig: resuming stack/stack"),
        "{}",
        stderr(&again)
    );
}

#[test]
fn up_adopts_a_checkout_made_by_hand_and_keeps_its_branch() {
    let stack = Stack::real();
    let root = stack.thread_root("t3-made");
    std::fs::create_dir_all(stack.threads_dir()).expect("mkdir");
    stack.git(
        stack.root(),
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "wito/feature",
            &root.display().to_string(),
            "HEAD",
        ],
    );
    stack.git(
        &stack.clone_dir("rig"),
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "wito/feature",
            &root.join("repos/rig").display().to_string(),
            "main",
        ],
    );

    let out = stack
        .pot(&["up", "chat"])
        .current_dir(root.join("repos/rig"))
        .output()
        .expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    let err = stderr(&out);
    assert!(err.contains("repo rig: resuming wito/feature"), "{err}");
    assert!(
        err.contains("repo ui: creating wito/feature from main"),
        "{err}"
    );
    assert_eq!(branch_of(&stack, &root.join("repos/ui")), "wito/feature");
    assert_eq!(
        stack.calls()[0].cwd,
        std::fs::canonicalize(&root)
            .expect("root")
            .join(".pot")
            .display()
            .to_string()
    );

    let ls = stack.pot(&["ls"]).output().expect("run pot");
    assert!(stdout(&ls).contains("  t3-made  2  "), "{}", stdout(&ls));
}

#[test]
fn repos_on_two_branches_are_refused() {
    let stack = Stack::real();
    stack.real_root("chat");
    for (repo, branch) in [("rig", "one"), ("ui", "two")] {
        stack.git(
            &stack.clone_dir(repo),
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                branch,
                &stack.worktree("chat", repo).display().to_string(),
                "main",
            ],
        );
    }

    let out = stack
        .pot(&["up", "chat", "--thread", "chat"])
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "stderr:\n{}", stderr(&out));
    assert!(
        stderr(&out).contains("repos on different branches: rig on one, ui on two"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn the_old_layout_is_refused_with_a_migrate_hint() {
    let stack = Stack::new();
    std::fs::create_dir_all(stack.root().join("threads/old/rig")).expect("mkdir");

    let out = stack.pot(&["status"]).output().expect("run pot");

    assert_eq!(out.status.code(), Some(2), "stderr:\n{}", stderr(&out));
    let err = stderr(&out);
    assert!(err.contains("old threads/<thread> layout"), "{err}");
    assert!(err.contains("pot migrate"), "{err}");
}
