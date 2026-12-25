//! `pot clean`: remove a thread's worktrees and branches, then its checkout.
//!
//! The thread's state is derived exactly as `status` derives it, so a thread
//! that cannot be inspected cannot be removed either.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use crate::clone;
use crate::config::{is_plain_name, ConfigError, Manifest};
use crate::exec::{self, Cmd, Runner};
use crate::git;
use crate::layout::{Layout, Root};
use crate::progress::Progress;
use crate::thread;

/// Remove the thread: in a thread root, every repo worktree and branch, then
/// the checkout itself and its stack branch; in the primary checkout, switch
/// every canonical clone back to its ref and delete the thread branch.
///
/// Dirty worktrees, commits on neither the repo's ref nor `origin/<ref>`, and
/// directories that are not a registered worktree are refused unless `force`
/// is set: nothing is removed and the message names every repo. A thread
/// root's own stack files count as a worktree too. Its stack branch is deleted
/// only when the stack's default branch, local or on origin, already has its
/// work, and kept with a note otherwise. A registered worktree whose directory
/// is already gone is pruned; its branch is kept, because pot cannot inspect
/// it. With `dry_run`, print the commands and change nothing (no fetch either).
pub fn clean(
    m: &Manifest,
    layout: &Layout,
    thread: &str,
    dry_run: bool,
    force: bool,
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<()> {
    if !is_plain_name(thread) {
        return Err(ConfigError::UnknownThread {
            name: thread.to_string(),
        }
        .into());
    }
    let root = layout.thread(thread)?.clone();
    let m = if root.path == m.root {
        m.clone()
    } else {
        thread::manifest(layout, &root)?
    };
    let m = &m;
    exec::require_git()?;
    thread::ensure_not_running(m, thread, &root.project_dir(), "cleaning", progress, runner)?;

    progress.info(format!("thread {thread}: checking worktree state"));
    let rows = thread::rows(m, &root, progress, runner)?;
    let git_bin = exec::git_bin();

    let mut dirty: Vec<&str> = rows
        .iter()
        .filter(|row| row.dirty)
        .map(|row| row.repo.as_str())
        .collect();
    let excludes = own_paths(m);
    let stack_dirty = !root.primary
        && git::stack_changes(runner, &git_bin, &root.path, &excludes)
            .with_context(|| {
                format!(
                    "cannot read the stack files' state in {}",
                    root.path.display()
                )
            })?
            .dirty();
    if stack_dirty {
        dirty.push("the stack files");
    }
    if !dirty.is_empty() && !force {
        bail!(
            "thread '{thread}' has dirty worktrees: {}; nothing removed (use --force)",
            dirty.join(", ")
        );
    }

    // A clean worktree can still hold commits that are not on the repo's ref.
    // `branch -D` would delete them, so refuse until the caller says --force.
    // A branch whose work is already merged (a squash merge) is Ahead 0. The
    // local ref may lag behind origin, so a branch merged there counts too.
    let mut unmerged: Vec<&str> = Vec::new();
    for row in rows.iter().filter(|row| row.ahead > 0) {
        let merged_on_origin = match (m.repos.get(&row.repo), row.head.as_deref()) {
            (Some(repo), Some(head)) => on_origin(
                runner,
                &git_bin,
                &repo.clone,
                &repo.base_ref,
                head,
                dry_run,
                progress,
                &format!("repo {}", row.repo),
            )?,
            _ => false,
        };
        if !merged_on_origin {
            unmerged.push(row.repo.as_str());
        }
    }
    if !unmerged.is_empty() && !force {
        bail!(
            "thread '{thread}' has commits not on the repo's ref: {}; nothing removed (use --force)",
            unmerged.join(", ")
        );
    }

    let strays = if root.primary {
        Vec::new()
    } else {
        stray_directories(m, &root, &rows)
    };
    if !strays.is_empty() && !force {
        bail!(
            "thread '{thread}' has directories that are not worktrees of their repo: {}; nothing removed (use --force)",
            strays.join(", ")
        );
    }

    let mut commands: Vec<(String, String, Cmd)> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    for row in &rows {
        let Some(repo) = m.repos.get(&row.repo) else {
            continue;
        };
        let path = Path::new(&row.path);
        if root.primary {
            // The canonical clone stays; it returns to its ref.
            if row.branch == "-" || row.branch == repo.base_ref {
                continue;
            }
            commands.push((
                row.repo.clone(),
                format!("switching back to {}", repo.base_ref),
                Cmd::new(git::switch_argv(
                    &git_bin,
                    &repo.clone,
                    &repo.base_ref,
                    None,
                )),
            ));
        } else {
            commands.push((
                row.repo.clone(),
                format!("removing worktree {}", row.path),
                Cmd::new(git::worktree_remove_argv(&git_bin, &repo.clone, path)),
            ));
        }
        // A detached worktree has no branch to delete.
        if row.branch != "-" {
            commands.push((
                row.repo.clone(),
                format!("deleting branch {}", row.branch),
                Cmd::new(git::branch_delete_argv(&git_bin, &repo.clone, &row.branch)),
            ));
        }
    }
    if !root.primary {
        for (name, repo) in &m.repos {
            let path = root.path.join(&repo.clone_rel);
            if path.exists() || !clone::is_git_checkout(&repo.clone) {
                continue;
            }
            let entries = git::worktrees(runner, &git_bin, &repo.clone)
                .with_context(|| format!("cannot list the worktrees of repo '{name}'"))?;
            if entries.iter().any(|entry| entry.path == path) {
                commands.push((
                    name.clone(),
                    format!("pruning the missing worktree {}", path.display()),
                    Cmd::new(git::worktree_prune_argv(&git_bin, &repo.clone)),
                ));
            }
        }

        // The checkout itself. `--force` because its `.pot` project and any
        // ignored files are not the stack's; its own changes were checked.
        commands.push((
            "stack".to_string(),
            format!("removing the checkout {}", root.path.display()),
            Cmd::new(force_remove_argv(&git_bin, &layout.primary, &root.path)),
        ));
        if let Some(branch) = &root.branch {
            if force || stack_branch_merged(m, layout, branch, dry_run, progress, runner)? {
                commands.push((
                    "stack".to_string(),
                    format!("deleting branch {branch}"),
                    Cmd::new(git::branch_delete_argv(&git_bin, &layout.primary, branch)),
                ));
            } else {
                notes.push(format!(
                    "stack branch {branch} has commits not on {}; kept",
                    m.stack.default_branch
                ));
            }
        }
    }

    let project_files = project_files(&root);
    if dry_run {
        for (_, _, cmd) in &commands {
            println!("{}", cmd.display());
        }
        if root.primary {
            for path in &project_files {
                println!("rm -rf {}", exec::shell_quote(&path.display().to_string()));
            }
        }
        for note in &notes {
            progress.info(format!("thread {thread}: {note}"));
        }
        return Ok(());
    }

    let mut removed: Vec<&str> = Vec::with_capacity(commands.len());
    for (repo, action, cmd) in &commands {
        let output = match progress.run(runner, cmd, format!("repo {repo}: {action}")) {
            Ok(output) => output,
            Err(err) => bail!(
                "`{}` could not run: {err:#}\nremoved: {}",
                cmd.display(),
                summarize(&removed)
            ),
        };
        if !output.success() {
            let tail = output.stderr_tail(20);
            let tail = if tail.trim().is_empty() {
                "<no stderr>".to_string()
            } else {
                tail
            };
            bail!(
                "`{}` exited {}\nstderr:\n{}\nremoved: {}",
                cmd.display(),
                output.status,
                tail,
                summarize(&removed)
            );
        }
        if !removed.contains(&repo.as_str()) {
            removed.push(repo.as_str());
        }
    }

    if root.primary {
        for path in &project_files {
            if path.is_dir() {
                fs::remove_dir_all(path)
            } else {
                fs::remove_file(path)
            }
            .with_context(|| format!("cannot remove {}", path.display()))?;
        }
    } else if root.path.exists() {
        fs::remove_dir_all(&root.path)
            .with_context(|| format!("cannot remove {}", root.path.display()))?;
    }
    for note in &notes {
        progress.info(format!("thread {thread}: {note}"));
    }
    progress.info(format!(
        "thread {thread}: removed ({} repo(s))",
        removed.iter().filter(|repo| **repo != "stack").count()
    ));
    Ok(())
}

/// The thread's devenv state in the primary checkout, which `clean` removes
/// while the checkout itself stays.
fn project_files(root: &Root) -> Vec<PathBuf> {
    let project = root.project_dir();
    ["profile", "devenv.lock", ".devenv"]
        .iter()
        .map(|name| project.join(name))
        .filter(|path| path.exists())
        .collect()
}

/// Paths in a thread root that belong to the thread, not to the stack repo:
/// each repo worktree and the `.pot` project.
fn own_paths(m: &Manifest) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = m
        .repos
        .values()
        .map(|repo| repo.clone_rel.clone())
        .collect();
    paths.push(PathBuf::from(".pot"));
    paths
}

/// True when the stack's default branch already has the work of `branch`,
/// locally or on origin.
fn stack_branch_merged(
    m: &Manifest,
    layout: &Layout,
    branch: &str,
    dry_run: bool,
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<bool> {
    let git_bin = exec::git_bin();
    let default = &m.stack.default_branch;
    let base = git::resolve_base(runner, &git_bin, &layout.primary, default)?;
    if git::ahead(runner, &git_bin, &layout.primary, &base, branch)? == 0 {
        return Ok(true);
    }
    on_origin(
        runner,
        &git_bin,
        &layout.primary,
        default,
        branch,
        dry_run,
        progress,
        "stack",
    )
}

/// True when `origin/<reference>` already has the work of `head`, which the
/// local `reference` does not: the thread merged upstream and the canonical
/// clone has not been pulled yet. Fetches `origin <reference>` first, which
/// moves only that remote-tracking ref, so no worktree or thread changes. A
/// dry run skips the fetch and uses the ref as it is. A clone without an
/// origin, a failed fetch or a missing `origin/<reference>` count as not
/// merged.
#[allow(clippy::too_many_arguments)]
fn on_origin(
    runner: &dyn Runner,
    git_bin: &str,
    clone: &Path,
    reference: &str,
    head: &str,
    dry_run: bool,
    progress: &Progress,
    label: &str,
) -> Result<bool> {
    if !runner
        .run(&Cmd::new(git::origin_url_argv(git_bin, clone)))?
        .success()
    {
        return Ok(false);
    }
    if !dry_run {
        let fetch = Cmd::new(git::fetch_origin_argv(git_bin, clone, reference));
        let output = progress.run(
            runner,
            &fetch,
            format!("{label}: fetching origin/{reference}"),
        )?;
        if !output.success() {
            progress.info(format!(
                "{label}: `{}` exited {}; using the last fetched origin/{reference}",
                fetch.display(),
                output.status
            ));
        }
    }
    let remote = format!("refs/remotes/origin/{reference}");
    if !git::ref_exists(runner, git_bin, clone, &remote)? {
        return Ok(false);
    }
    Ok(git::ahead(runner, git_bin, clone, &remote, head)? == 0)
}

/// `git -C <primary> worktree remove --force <root>`
fn force_remove_argv(git: &str, primary: &Path, root: &Path) -> Vec<String> {
    git::worktree_remove_argv(git, primary, root)
}

/// Directories in the thread root's repo folders (`repos/` by default) that
/// no row covers: a repo dropped from the manifest, or a directory its
/// canonical clone does not list as a worktree. Removing the checkout would
/// delete them, so `clean` refuses them without `--force`.
fn stray_directories(m: &Manifest, root: &Root, rows: &[thread::Row]) -> Vec<String> {
    let mut parents: Vec<PathBuf> = m
        .repos
        .values()
        .filter_map(|repo| repo.clone_rel.parent().map(Path::to_path_buf))
        .filter(|parent| !parent.as_os_str().is_empty())
        .collect();
    parents.sort();
    parents.dedup();

    let covered: Vec<PathBuf> = rows
        .iter()
        .filter_map(|row| m.repos.get(&row.repo))
        .map(|repo| root.path.join(&repo.clone_rel))
        .collect();
    let mut strays = Vec::new();
    for parent in parents {
        let Ok(entries) = fs::read_dir(root.path.join(&parent)) else {
            continue;
        };
        for entry in entries.flatten() {
            if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                continue;
            }
            if covered.contains(&entry.path()) {
                continue;
            }
            strays.push(parent.join(entry.file_name()).display().to_string());
        }
    }
    for (name, repo) in &m.repos {
        let path = root.path.join(&repo.clone_rel);
        let shown = repo.clone_rel.display().to_string();
        if path.is_dir() && !covered.contains(&path) && !strays.contains(&shown) {
            strays.push(name.clone());
        }
    }
    strays.sort();
    strays
}

fn summarize(repos: &[&str]) -> String {
    if repos.is_empty() {
        "none".to_string()
    } else {
        repos.join(", ")
    }
}
