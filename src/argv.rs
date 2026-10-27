//! Exact argv assembly for the two subprocess boundaries.
//!
//! Every function is pure: it returns the vector to run and touches nothing.

use std::path::Path;

use crate::plan::{ThreadPlan, Worktree};

/// `wt -C <clone> --config-set 'worktree-path = "<root>/threads/<thread>/{{ repo }}"' switch …`
pub fn switch_argv(
    wt: &str,
    root: &Path,
    w: &Worktree,
    branch: &str,
    base: &str,
    create: bool,
) -> Vec<String> {
    let mut argv = vec![
        wt.to_string(),
        "-C".to_string(),
        w.clone.display().to_string(),
        "--config-set".to_string(),
        worktree_path_config(root, w),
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

/// `wt -C <clone> remove <branch> --force --force-delete --yes`
pub fn remove_argv(wt: &str, w: &Worktree, branch: &str) -> Vec<String> {
    remove_argv_for(wt, &w.clone, branch)
}

/// `wt -C <clone> remove <branch> --force --force-delete --yes`, from the
/// clone path alone: `clean` reads the branch from a worktrunk row.
pub fn remove_argv_for(wt: &str, clone: &Path, branch: &str) -> Vec<String> {
    vec![
        wt.to_string(),
        "-C".to_string(),
        clone.display().to_string(),
        "remove".to_string(),
        branch.to_string(),
        "--force".to_string(),
        "--force-delete".to_string(),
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

/// `devenv -o <repo> path:<worktree> … up`
pub fn up_argv(devenv: &str, plan: &ThreadPlan) -> Vec<String> {
    let mut argv = vec![devenv.to_string()];
    for worktree in &plan.worktrees {
        argv.push("-o".to_string());
        argv.push(worktree.repo.clone());
        argv.push(format!("path:{}", worktree.path.display()));
    }
    argv.push("up".to_string());
    argv
}

/// `devenv down`
pub fn down_argv(devenv: &str) -> Vec<String> {
    vec![devenv.to_string(), "down".to_string()]
}

/// `devenv test` — canonical refs, no overrides.
pub fn test_argv(devenv: &str) -> Vec<String> {
    vec![devenv.to_string(), "test".to_string()]
}

/// The per-call worktrunk config that keeps worktrees inside the thread.
fn worktree_path_config(root: &Path, w: &Worktree) -> String {
    let thread_dir = w
        .path
        .parent()
        .map(|parent| parent.strip_prefix(root).unwrap_or(parent))
        .unwrap_or_else(|| Path::new(""));
    let path = root.join(thread_dir).join("{{ repo }}");
    format!("worktree-path = \"{}\"", path.display())
}
