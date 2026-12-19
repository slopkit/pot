//! Exact argv assembly for the subprocesses pot runs.
//!
//! Every function is pure: it returns the vector to run and touches nothing.

use std::collections::BTreeSet;
use std::path::Path;

use crate::plan::{ThreadPlan, Worktree};

/// `<twig> new -b <branch> <path> <base>` for a new branch, or
/// `<twig> new <path> <branch>` to check out an existing one, where `<twig>`
/// is `pot __twig` (or `POT_TWIG`).
///
/// Twig runs from the clone directory and creates an ordinary linked worktree,
/// so git lists it and removes it like any other. It never overwrites an
/// existing destination.
pub fn twig_new_argv(
    twig: &[String],
    w: &Worktree,
    branch: &str,
    base: &str,
    create: bool,
) -> Vec<String> {
    let mut argv = twig.to_vec();
    argv.push("new".to_string());
    if create {
        argv.push("-b".to_string());
        argv.push(branch.to_string());
        argv.push(w.path.display().to_string());
        argv.push(base.to_string());
    } else {
        argv.push(w.path.display().to_string());
        argv.push(branch.to_string());
    }
    argv
}

/// `devenv --from path:<profile> -o <repo> path:<worktree> … up`
///
/// `--from` loads the profile's `devenv.nix` and `devenv.yaml` while the
/// per-thread project directory is the working directory. That keeps the
/// profile shared and the process manager, ports, and `.devenv` state
/// per thread.
///
/// Only repos in `inputs`, the inputs the profile's `devenv.yaml` declares,
/// get an `-o`: devenv refuses to override an input it does not declare.
pub fn up_argv(devenv: &str, plan: &ThreadPlan, inputs: &BTreeSet<String>) -> Vec<String> {
    let mut argv = vec![
        devenv.to_string(),
        "--from".to_string(),
        format!("path:{}", plan.devenv_dir.display()),
    ];
    for worktree in plan.worktrees.iter().filter(|w| inputs.contains(&w.repo)) {
        argv.push("-o".to_string());
        argv.push(worktree.repo.clone());
        argv.push(format!("path:{}", worktree.path.display()));
    }
    argv.push("up".to_string());
    argv
}

/// `devenv --from path:<profile> down`
pub fn down_argv(devenv: &str, profile_dir: &Path) -> Vec<String> {
    vec![
        devenv.to_string(),
        "--from".to_string(),
        format!("path:{}", profile_dir.display()),
        "down".to_string(),
    ]
}

/// `devenv test` — canonical refs, no overrides.
pub fn test_argv(devenv: &str) -> Vec<String> {
    vec![devenv.to_string(), "test".to_string()]
}

/// `git -C <path> rev-parse --abbrev-ref HEAD`
///
/// Prints the checked-out branch, or `HEAD` when detached.
pub fn git_head_argv(git: &str, path: &Path) -> Vec<String> {
    vec![
        git.to_string(),
        "-C".to_string(),
        path.display().to_string(),
        "rev-parse".to_string(),
        "--abbrev-ref".to_string(),
        "HEAD".to_string(),
    ]
}

/// `git -C <path> status --porcelain` — any output is local work.
pub fn git_status_argv(git: &str, path: &Path) -> Vec<String> {
    vec![
        git.to_string(),
        "-C".to_string(),
        path.display().to_string(),
        "status".to_string(),
        "--porcelain".to_string(),
    ]
}

/// `git -C <path> rev-parse --git-path <name>`
///
/// The printed path exists only when git has that file, so callers check the
/// filesystem, not the exit status.
pub fn git_path_argv(git: &str, path: &Path, name: &str) -> Vec<String> {
    vec![
        git.to_string(),
        "-C".to_string(),
        path.display().to_string(),
        "rev-parse".to_string(),
        "--git-path".to_string(),
        name.to_string(),
    ]
}

/// `git -C <clone> rev-list --count <range>`
pub fn git_rev_list_count_argv(git: &str, clone: &Path, range: &str) -> Vec<String> {
    vec![
        git.to_string(),
        "-C".to_string(),
        clone.display().to_string(),
        "rev-list".to_string(),
        "--count".to_string(),
        range.to_string(),
    ]
}

/// `git -C <clone> fetch <remote> <ref>`
pub fn git_fetch_argv(git: &str, clone: &Path, remote: &str, reference: &str) -> Vec<String> {
    vec![
        git.to_string(),
        "-C".to_string(),
        clone.display().to_string(),
        "fetch".to_string(),
        remote.to_string(),
        reference.to_string(),
    ]
}

/// `git -C <clone> merge --ff-only <target>`
pub fn git_merge_ff_only_argv(git: &str, clone: &Path, target: &str) -> Vec<String> {
    vec![
        git.to_string(),
        "-C".to_string(),
        clone.display().to_string(),
        "merge".to_string(),
        "--ff-only".to_string(),
        target.to_string(),
    ]
}

/// `git -C <clone> checkout <ref>`
pub fn git_checkout_argv(git: &str, clone: &Path, reference: &str) -> Vec<String> {
    vec![
        git.to_string(),
        "-C".to_string(),
        clone.display().to_string(),
        "checkout".to_string(),
        reference.to_string(),
    ]
}

/// `git -C <worktree> rebase <onto>`
pub fn git_rebase_argv(git: &str, worktree: &Path, onto: &str) -> Vec<String> {
    vec![
        git.to_string(),
        "-C".to_string(),
        worktree.display().to_string(),
        "rebase".to_string(),
        onto.to_string(),
    ]
}
