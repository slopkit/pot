//! Exact argv assembly for the two subprocess boundaries.
//!
//! Every function is pure: it returns the vector to run and touches nothing.

use std::path::Path;

use crate::plan::{ThreadPlan, Worktree};

/// `wt -C <clone> --config-set 'worktree-path = "<absolute worktree>"' switch …`
///
/// The path is literal, not worktrunk's `{{ repo }}` template. Worktrunk fills
/// `{{ repo }}` with the clone directory name, which need not match the
/// manifest repo name, and two clones can share a basename.
pub fn switch_argv(wt: &str, w: &Worktree, branch: &str, base: &str, create: bool) -> Vec<String> {
    let mut argv = vec![
        wt.to_string(),
        "-C".to_string(),
        w.clone.display().to_string(),
        "--config-set".to_string(),
        worktree_path_config(w),
        "switch".to_string(),
    ];

    if create {
        argv.push("--create".to_string());
        argv.push(branch.to_string());
        argv.push("--base".to_string());
        argv.push(base.to_string());
    } else {
        argv.push(branch.to_string());
    }

    for flag in ["--no-cd", "--no-hooks", "--yes", "--format=json"] {
        argv.push(flag.to_string());
    }
    argv
}

/// `wt -C <clone> step copy-ignored --from <seed> --to <thread>`
///
/// Copies one repo's gitignored files from the seed thread's worktree into the
/// new thread's worktree. Worktrunk reflinks where the filesystem supports it,
/// so a multi-GB `target/` costs no extra disk; elsewhere it is a full copy.
/// Both ends are named branches, so the call does not depend on the current
/// directory and never picks up worktrunk's "current worktree" default.
pub fn copy_ignored_argv(wt: &str, clone: &Path, from: &str, to: &str) -> Vec<String> {
    vec![
        wt.to_string(),
        "-C".to_string(),
        clone.display().to_string(),
        "step".to_string(),
        "copy-ignored".to_string(),
        "--from".to_string(),
        from.to_string(),
        "--to".to_string(),
        to.to_string(),
    ]
}

/// `git-twig new -b <branch> <path> <base>` for a new branch, or
/// `git-twig new <path> <branch>` to check out an existing one.
///
/// Twig runs from the clone directory and creates an ordinary linked worktree,
/// so worktrunk still lists it and removes it. It never overwrites an existing
/// destination.
pub fn twig_new_argv(twig: &str, w: &Worktree, branch: &str, create: bool) -> Vec<String> {
    let mut argv = vec![twig.to_string(), "new".to_string()];
    if create {
        argv.push("-b".to_string());
        argv.push(branch.to_string());
        argv.push(w.path.display().to_string());
        argv.push(w.base.clone());
    } else {
        argv.push(w.path.display().to_string());
        argv.push(branch.to_string());
    }
    argv
}

/// `wt -C <clone> remove <branch-or-path> --force --force-delete --foreground
/// --no-hooks --yes`, from the clone path alone: `clean` reads the branch from
/// a worktrunk row. `--foreground` makes worktrunk remove the worktree before
/// pot deletes the thread directory. `--no-hooks` keeps user worktrunk hooks
/// out of a pot cleanup.
pub fn remove_argv_for(wt: &str, clone: &Path, target: &str) -> Vec<String> {
    vec![
        wt.to_string(),
        "-C".to_string(),
        clone.display().to_string(),
        "remove".to_string(),
        target.to_string(),
        "--force".to_string(),
        "--force-delete".to_string(),
        "--foreground".to_string(),
        "--no-hooks".to_string(),
        "--yes".to_string(),
    ]
}

/// `wt -C <clone> list --format=json [--branches]`
pub fn list_argv(wt: &str, clone: &Path, branches: bool) -> Vec<String> {
    let mut argv = vec![
        wt.to_string(),
        "-C".to_string(),
        clone.display().to_string(),
        "list".to_string(),
        "--format=json".to_string(),
    ];
    if branches {
        argv.push("--branches".to_string());
    }
    argv
}

/// `devenv --from path:<profile> -o <repo> path:<worktree> … up`
///
/// `--from` loads the profile's `devenv.nix` and `devenv.yaml` while the
/// per-thread project directory is the working directory. That keeps the
/// profile shared and the process manager, ports, and `.devenv` state
/// per thread.
pub fn up_argv(devenv: &str, plan: &ThreadPlan) -> Vec<String> {
    let mut argv = vec![
        devenv.to_string(),
        "--from".to_string(),
        format!("path:{}", plan.devenv_dir.display()),
    ];
    for worktree in &plan.worktrees {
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

/// The per-call worktrunk config that keeps worktrees inside the thread.
fn worktree_path_config(w: &Worktree) -> String {
    format!("worktree-path = \"{}\"", w.path.display())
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
