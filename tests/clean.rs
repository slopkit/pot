mod helpers;

use helpers::Stack;

fn stdout(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// The worktree paths the canonical clone of `repo` still registers.
fn registered(stack: &Stack, repo: &str) -> Vec<String> {
    stack
        .git(&stack.clone_dir(repo), &["worktree", "list", "--porcelain"])
        .lines()
        .filter_map(|line| line.strip_prefix("worktree "))
        .map(str::to_string)
        .collect()
}

fn has_branch(stack: &Stack, repo: &str, branch: &str) -> bool {
    !stack
        .git(&stack.clone_dir(repo), &["branch", "--list", branch])
        .is_empty()
}

#[test]
fn clean_removes_every_worktree_and_branch_then_the_thread_directory() {
    let stack = Stack::real();
    stack.real_thread("chat", &["rig", "ui"]);
    stack.project("chat", "chat");

    let out = stack.pot(&["clean", "chat"]).output().expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    for repo in ["rig", "ui"] {
        assert_eq!(
            registered(&stack, repo).len(),
            1,
            "{repo} still has a worktree"
        );
        assert!(
            !has_branch(&stack, repo, "stack/chat"),
            "{repo} kept the branch"
        );
    }
    assert!(
        !stack.thread_root("chat").exists(),
        "the checkout is still there"
    );
    assert_eq!(
        stack.git(stack.root(), &["branch", "--list", "stack/chat"]),
        "",
        "the merged stack branch was kept"
    );
}

#[test]
fn clean_refuses_a_running_thread() {
    let stack = Stack::real();
    stack.real_thread("chat", &["rig"]);
    stack.project("chat", "chat");

    let out = stack
        .pot(&["clean", "chat"])
        .env("PROCESSES_RUNNING", "1")
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "stderr:\n{}", stderr(&out));
    let err = stderr(&out);
    assert!(err.contains("is still running"), "{err}");
    assert!(err.contains("pot down chat --thread chat"), "{err}");
    assert!(
        stack.worktree("chat", "rig").is_dir(),
        "a running thread was removed"
    );
}

#[test]
fn a_dirty_thread_is_refused_and_nothing_is_removed() {
    let stack = Stack::real();
    stack.real_thread("chat", &["rig", "ui"]);
    std::fs::write(stack.worktree("chat", "rig").join("README"), "edit\n").expect("modify");
    std::fs::write(stack.worktree("chat", "ui").join("new.txt"), "new\n").expect("untracked");

    let out = stack.pot(&["clean", "chat"]).output().expect("run pot");

    assert_eq!(out.status.code(), Some(1), "stderr:\n{}", stderr(&out));
    let err = stderr(&out);
    assert!(err.contains("dirty worktrees: rig, ui"), "{err}");
    assert!(stack.worktree("chat", "rig").is_dir());
    assert!(has_branch(&stack, "rig", "stack/chat"));
}

#[test]
fn force_removes_a_dirty_thread() {
    let stack = Stack::real();
    stack.real_thread("chat", &["rig"]);
    std::fs::write(stack.worktree("chat", "rig").join("README"), "edit\n").expect("modify");

    let out = stack
        .pot(&["clean", "chat", "--force"])
        .output()
        .expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    assert!(!stack.thread_root("chat").exists());
    assert!(!has_branch(&stack, "rig", "stack/chat"));
}

#[test]
fn dry_run_prints_the_commands_and_removes_nothing() {
    let stack = Stack::real();
    stack.real_thread("chat", &["rig"]);
    let clone = stack.clone_dir("rig").display().to_string();
    let path = std::fs::canonicalize(stack.worktree("chat", "rig"))
        .expect("canonical")
        .display()
        .to_string();

    let out = stack
        .pot(&["clean", "chat", "--dry-run"])
        .output()
        .expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    let printed: Vec<String> = stdout(&out).lines().map(str::to_string).collect();
    assert_eq!(
        printed,
        vec![
            format!("git -C {clone} worktree remove --force {path}"),
            format!("git -C {clone} branch -D -- stack/chat"),
            format!(
                "git -C {} worktree remove --force {}",
                stack.root().display(),
                stack.thread_root("chat").display()
            ),
            format!("git -C {} branch -D -- stack/chat", stack.root().display()),
        ]
    );
    assert!(stack.thread_root("chat").is_dir());
    assert!(stack.worktree("chat", "rig").is_dir());
    assert!(has_branch(&stack, "rig", "stack/chat"));
}

#[test]
fn unmerged_commits_block_clean_without_force() {
    let stack = Stack::real();
    stack.real_thread("chat", &["rig", "ui"]);
    stack.commit(&stack.worktree("chat", "ui"), "work.txt", "w\n", "work");

    let out = stack.pot(&["clean", "chat"]).output().expect("run pot");

    assert_eq!(out.status.code(), Some(1), "stderr:\n{}", stderr(&out));
    assert!(
        stderr(&out).contains("commits not on the repo's ref: ui"),
        "{}",
        stderr(&out)
    );
    assert!(has_branch(&stack, "ui", "stack/chat"));
}

#[test]
fn force_removes_a_thread_with_unmerged_commits() {
    let stack = Stack::real();
    stack.real_thread("chat", &["rig"]);
    stack.commit(&stack.worktree("chat", "rig"), "work.txt", "w\n", "work");

    let out = stack
        .pot(&["clean", "chat", "--force"])
        .output()
        .expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    assert!(!has_branch(&stack, "rig", "stack/chat"));
}

#[test]
fn a_squash_merged_thread_is_cleaned_without_force() {
    let stack = Stack::real();
    stack.real_thread("chat", &["rig"]);
    let head = stack.commit(&stack.worktree("chat", "rig"), "work.txt", "w\n", "work");
    let clone = stack.clone_dir("rig");
    stack.git(&clone, &["merge", "--squash", "-q", &head]);
    stack.git(&clone, &["commit", "-q", "-m", "squash"]);

    let out = stack.pot(&["clean", "chat"]).output().expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    assert!(!has_branch(&stack, "rig", "stack/chat"));
}

#[test]
fn a_partly_merged_thread_still_needs_force() {
    let stack = Stack::real();
    stack.real_thread("chat", &["rig"]);
    let rig = stack.worktree("chat", "rig");
    let first = stack.commit(&rig, "a.txt", "a\n", "a");
    stack.commit(&rig, "b.txt", "b\n", "b");
    let clone = stack.clone_dir("rig");
    stack.git(&clone, &["merge", "--squash", "-q", &first]);
    stack.git(&clone, &["commit", "-q", "-m", "squash a"]);

    let out = stack.pot(&["clean", "chat"]).output().expect("run pot");

    assert_eq!(out.status.code(), Some(1), "stderr:\n{}", stderr(&out));
    assert!(has_branch(&stack, "rig", "stack/chat"));
}

#[test]
fn a_detached_worktree_is_removed_by_path_without_deleting_a_branch() {
    let stack = Stack::real();
    stack.real_thread("chat", &["rig"]);
    let rig = stack.worktree("chat", "rig");
    stack.git(&rig, &["checkout", "-q", "--detach"]);

    let dry = stack
        .pot(&["clean", "chat", "--dry-run"])
        .output()
        .expect("run pot");
    assert!(
        !stdout(&dry).contains("repos/rig branch -D"),
        "{}",
        stdout(&dry)
    );

    let out = stack.pot(&["clean", "chat"]).output().expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    assert_eq!(registered(&stack, "rig").len(), 1);
    assert!(
        has_branch(&stack, "rig", "stack/chat"),
        "the branch is not the worktree's"
    );
}

#[test]
fn a_worktree_whose_directory_is_gone_is_pruned_not_refused() {
    let stack = Stack::real();
    stack.real_thread("chat", &["rig", "ui"]);
    std::fs::remove_dir_all(stack.worktree("chat", "ui")).expect("delete ui worktree");

    let out = stack.pot(&["clean", "chat"]).output().expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    assert_eq!(registered(&stack, "ui").len(), 1, "ui was not pruned");
    assert!(
        stderr(&out).contains("pruning the missing worktree"),
        "{}",
        stderr(&out)
    );
    assert!(
        has_branch(&stack, "ui", "stack/chat"),
        "pot cannot inspect it, so it keeps it"
    );
}

#[test]
fn a_directory_that_is_not_a_worktree_blocks_clean() {
    let stack = Stack::real();
    stack.real_thread("chat", &["rig"]);
    stack.bare_thread_dir("chat", &["old-repo"]);

    let out = stack.pot(&["clean", "chat"]).output().expect("run pot");

    assert_eq!(out.status.code(), Some(1), "stderr:\n{}", stderr(&out));
    let err = stderr(&out);
    assert!(
        err.contains("not worktrees of their repo: repos/old-repo"),
        "{err}"
    );
    assert!(stack.worktree("chat", "rig").is_dir());
}

#[test]
fn clean_through_a_symlinked_root_still_refuses_a_dirty_thread() {
    let stack = Stack::real();
    stack.real_thread("chat", &["rig"]);
    std::fs::write(stack.worktree("chat", "rig").join("README"), "edit\n").expect("modify");
    let link = stack.root().with_extension("link");
    std::os::unix::fs::symlink(stack.root(), &link).expect("symlink root");

    let out = stack
        .pot(&["clean", "chat"])
        .env("POT_ROOT", &link)
        .output()
        .expect("run pot");

    let _ = std::fs::remove_file(&link);
    assert_eq!(out.status.code(), Some(1), "stderr:\n{}", stderr(&out));
    assert!(
        stderr(&out).contains("dirty worktrees: rig"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn unknown_thread_is_a_usage_error() {
    let stack = Stack::real();

    let out = stack.pot(&["clean", "nope"]).output().expect("run pot");

    assert_eq!(out.status.code(), Some(2), "stderr:\n{}", stderr(&out));
    assert!(
        stderr(&out).contains("unknown thread 'nope'"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn a_thread_name_that_is_a_path_is_refused() {
    let stack = Stack::real();
    std::fs::create_dir_all(stack.root().join("escape")).expect("mkdir");

    let out = stack
        .pot(&["clean", "../escape"])
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(2), "stderr:\n{}", stderr(&out));
    assert!(stack.root().join("escape").exists());
}

#[test]
fn changed_stack_files_in_the_checkout_block_clean() {
    let stack = Stack::real();
    stack.real_thread("chat", &["rig"]);
    std::fs::write(
        stack.thread_root("chat").join("profiles/chat/devenv.nix"),
        "{ }\n",
    )
    .expect("edit");

    let out = stack.pot(&["clean", "chat"]).output().expect("run pot");

    assert_eq!(out.status.code(), Some(1), "stderr:\n{}", stderr(&out));
    assert!(
        stderr(&out).contains("dirty worktrees: the stack files"),
        "{}",
        stderr(&out)
    );
    assert!(stack.thread_root("chat").is_dir());
}

#[test]
fn an_unmerged_stack_branch_is_kept_with_a_note() {
    let stack = Stack::real();
    stack.real_thread("chat", &["rig"]);
    stack.commit(
        &stack.thread_root("chat"),
        "profiles/note.txt",
        "n\n",
        "profile work",
    );

    let out = stack.pot(&["clean", "chat"]).output().expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    assert!(!stack.thread_root("chat").exists());
    assert!(
        stderr(&out).contains("stack branch stack/chat has commits not on main; kept"),
        "{}",
        stderr(&out)
    );
    assert_eq!(
        stack.git(stack.root(), &["branch", "--list", "stack/chat"]),
        "stack/chat"
    );
}

#[test]
fn the_primary_thread_returns_the_clones_to_their_ref() {
    let stack = Stack::real();
    for repo in ["rig", "ui"] {
        stack.git(
            &stack.clone_dir(repo),
            &["switch", "-q", "-c", "stack/stack"],
        );
    }
    stack.primary_project("chat");

    let out = stack.pot(&["clean", "stack"]).output().expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    for repo in ["rig", "ui"] {
        assert_eq!(
            stack.git(
                &stack.clone_dir(repo),
                &["rev-parse", "--abbrev-ref", "HEAD"]
            ),
            "main"
        );
        assert!(!has_branch(&stack, repo, "stack/stack"));
    }
    assert!(
        stack.clone_dir("rig").join("README").is_file(),
        "a clone went away"
    );
    assert!(!stack.root().join(".pot/profile").exists());
}

/// Give `dir` a bare origin with its current `main`, and return a separate
/// clone of that origin to merge in, as a forge would.
fn with_origin(stack: &Stack, dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    let bare = stack.base().join(format!("{name}-origin.git"));
    let upstream = stack.base().join(format!("{name}-upstream"));
    let (bare_s, upstream_s) = (bare.display().to_string(), upstream.display().to_string());
    stack.git(
        stack.base(),
        &["init", "-q", "--bare", "-b", "main", &bare_s],
    );
    stack.git(dir, &["remote", "add", "origin", &bare_s]);
    stack.git(dir, &["push", "-q", "origin", "main"]);
    stack.git(stack.base(), &["clone", "-q", &bare_s, &upstream_s]);
    upstream
}

/// Squash-merge `branch` of `dir` into origin's `main` without touching the
/// local `main` or `origin/main` of `dir`.
fn squash_on_origin(
    stack: &Stack,
    dir: &std::path::Path,
    upstream: &std::path::Path,
    branch: &str,
) {
    stack.git(dir, &["push", "-q", "origin", branch]);
    stack.git(upstream, &["fetch", "-q", "origin"]);
    stack.git(
        upstream,
        &["merge", "--squash", "-q", &format!("origin/{branch}")],
    );
    stack.git(upstream, &["commit", "-q", "-m", "squash"]);
    stack.git(upstream, &["push", "-q", "origin", "main"]);
}

#[test]
fn a_thread_merged_on_origin_is_cleaned_while_the_local_ref_is_behind() {
    let stack = Stack::real();
    stack.real_thread("chat", &["rig"]);
    let clone = stack.clone_dir("rig");
    let upstream = with_origin(&stack, &clone, "rig");
    stack.commit(&stack.worktree("chat", "rig"), "work.txt", "w\n", "work");
    squash_on_origin(&stack, &clone, &upstream, "stack/chat");
    let local_main = stack.git(&clone, &["rev-parse", "main"]);

    let out = stack.pot(&["clean", "chat"]).output().expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    assert!(!has_branch(&stack, "rig", "stack/chat"));
    assert!(!stack.thread_root("chat").exists());
    assert_eq!(
        stack.git(&clone, &["rev-parse", "main"]),
        local_main,
        "clean moved the local ref"
    );
}

#[test]
fn a_thread_not_merged_on_origin_still_needs_force() {
    let stack = Stack::real();
    stack.real_thread("chat", &["rig"]);
    let clone = stack.clone_dir("rig");
    with_origin(&stack, &clone, "rig");
    stack.commit(&stack.worktree("chat", "rig"), "work.txt", "w\n", "work");

    let out = stack.pot(&["clean", "chat"]).output().expect("run pot");

    assert_eq!(out.status.code(), Some(1), "stderr:\n{}", stderr(&out));
    assert!(
        stderr(&out).contains("commits not on the repo's ref: rig"),
        "{}",
        stderr(&out)
    );
    assert!(has_branch(&stack, "rig", "stack/chat"));
}

#[test]
fn a_stack_branch_merged_on_origin_is_deleted() {
    let stack = Stack::real();
    stack.real_thread("chat", &["rig"]);
    let upstream = with_origin(&stack, stack.root(), "stack");
    stack.commit(
        &stack.thread_root("chat"),
        "profiles/note.txt",
        "n\n",
        "profile work",
    );
    squash_on_origin(&stack, stack.root(), &upstream, "stack/chat");

    let out = stack.pot(&["clean", "chat"]).output().expect("run pot");

    assert!(out.status.success(), "stderr:\n{}", stderr(&out));
    assert!(!stderr(&out).contains("kept"), "{}", stderr(&out));
    assert_eq!(
        stack.git(stack.root(), &["branch", "--list", "stack/chat"]),
        "",
        "the stack branch merged on origin was kept"
    );
}
