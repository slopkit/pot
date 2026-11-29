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

/// The devenv line `pot up` ends with for the default two-repo profile.
fn devenv_line(stack: &Stack, thread: &str) -> String {
    line(&[
        stack.devenv.display().to_string(),
        "--from".to_string(),
        format!("path:{}", stack.root().join("profiles/chat").display()),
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
        .pot(&["up", "chat", "--dry-run"])
        .output()
        .expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    let expected = vec![
        add_new(&stack, "rig", "chat", "stack/chat", "refs/heads/main"),
        add_new(&stack, "ui", "chat", "stack/chat", "refs/heads/main"),
        devenv_line(&stack, "chat"),
    ];
    let printed: Vec<String> = stdout(&out).lines().map(str::to_string).collect();
    assert_eq!(printed, expected);
    assert!(
        !stack.root().join("threads").exists(),
        "dry run created threads/"
    );
    assert!(
        stack.calls().is_empty(),
        "dry run ran devenv: {:?}",
        stack.calls()
    );
    assert!(
        !stack.root().join(".pot/threads/chat").exists(),
        "dry run wrote the project directory"
    );
}

#[test]
fn up_creates_each_worktree_on_the_thread_branch_then_execs_devenv() {
    let stack = Stack::real();

    let out = stack.pot(&["up", "chat"]).output().expect("run pot");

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
        stack.root().join(".pot/threads/chat").display().to_string()
    );
    assert_eq!(
        std::fs::read_to_string(stack.root().join(".pot/threads/chat/profile"))
            .expect("read marker"),
        "chat\n"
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
fn up_resumes_existing_worktrees_without_creating_anything() {
    let stack = Stack::real();
    let first = stack.pot(&["up", "chat"]).output().expect("run pot");
    assert!(first.status.success(), "stderr:\n{}", stderr(&first));
    let marker = stack.worktree("chat", "rig").join("keep.txt");
    std::fs::write(&marker, "local work\n").expect("write marker");

    let out = stack.pot(&["up", "chat"]).output().expect("run pot");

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
        .pot(&["up", "chat", "--dry-run"])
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

    let out = stack.pot(&["up", "chat"]).output().expect("run pot");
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
        .pot(&["up", "chat", "--base", "develop", "--dry-run"])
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

    let out = stack.pot(&["up", "chat"]).output().expect("run pot");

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

    let out = stack.pot(&["up", "chat"]).output().expect("run pot");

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
    let ui = stack.worktree("chat", "ui");
    std::fs::create_dir_all(&ui).expect("mkdir");
    std::fs::write(ui.join("in-the-way"), "x").expect("write");

    let out = stack.pot(&["up", "chat"]).output().expect("run pot");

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
        .pot(&["up", "chat"])
        .env("POT_ROOT", &link)
        .output()
        .expect("run pot");
    assert!(first.status.success(), "stderr:\n{}", stderr(&first));

    let out = stack
        .pot(&["up", "chat"])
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
        .pot(&["up", "chat", "--dry-run"])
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

fn is_copy(call: &helpers::Call) -> bool {
    call.argv.iter().any(|arg| arg == "copy-ignored")
}

#[test]
fn seed_copies_gitignored_files_from_the_named_thread() {
    let stack = Stack::real_with_manifest(SEED_MANIFEST);
    stack.real_thread("cache", &["rig", "ui"]);

    let out = stack
        .pot(&["up", "chat", "--thread", "t1"])
        .output()
        .expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    let calls = stack.calls();
    let copies: Vec<&helpers::Call> = calls.iter().filter(|call| is_copy(call)).collect();
    assert_eq!(copies.len(), 2, "one copy per repo: {calls:?}");
    for call in &copies {
        assert_eq!(
            call.argv[call.argv.len() - 6..],
            [
                "step",
                "copy-ignored",
                "--from",
                "stack/cache",
                "--to",
                "stack/t1"
            ],
            "argv: {:?}",
            call.argv
        );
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
    let stack = Stack::real();
    let out = stack.pot(&["up", "chat"]).output().expect("run pot");
    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    assert!(!stack.calls().iter().any(is_copy), "{:?}", stack.calls());
}

#[test]
fn a_missing_seed_worktree_is_a_warning_not_a_failure() {
    let stack = Stack::real_with_manifest(SEED_MANIFEST);

    let out = stack
        .pot(&["up", "chat", "--thread", "t1"])
        .output()
        .expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    assert!(!stack.calls().iter().any(is_copy), "nothing to copy");
    assert!(stderr(&out).contains("has no worktree"), "{}", stderr(&out));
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

    let out = stack.pot(&["up", "chat"]).output().expect("run pot");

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
        .pot(&["up", "chat", "--dry-run"])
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

    let out = stack.pot(&["up", "chat"]).output().expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    assert!(!stack.calls().iter().any(is_twig), "{:?}", stack.calls());
}

#[test]
fn quiet_suppresses_progress_but_keeps_the_dry_run_plan() {
    let stack = Stack::real();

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

#[test]
fn twig_backend_runs_the_linked_twig_through_pot_itself() {
    let stack = Stack::real_with_manifest(TWIG_MANIFEST);

    let out = stack
        .pot(&["up", "chat", "--quiet"])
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
