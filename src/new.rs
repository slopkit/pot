//! `pot new`: give a thread its own checkout of the stack.
//!
//! A thread root is a linked worktree of the stack repo under `threads_dir`,
//! on branch `stack/<thread>`, made from the primary checkout's `HEAD`. It
//! carries its own `pot.toml` and profiles; its repo worktrees come from the
//! canonical clones in the primary checkout.

use std::fs;

use anyhow::{bail, Context, Result};

use crate::config::{is_plain_name, normalize, ConfigError, Manifest};
use crate::exec::{self, Cmd, Runner};
use crate::git;
use crate::layout::{Layout, Root};
use crate::progress::Progress;
use crate::thread;
use crate::up;

/// `pot new <thread>`: create the thread root, then, with a profile, its repo
/// worktrees and seed copy. Prints the thread root's path.
#[allow(clippy::too_many_arguments)]
pub fn new(
    m: &Manifest,
    layout: &Layout,
    name: &str,
    profile: Option<&str>,
    branch: Option<&str>,
    pile: Option<&str>,
    base: Option<&str>,
    dry_run: bool,
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<()> {
    exec::require_git()?;
    if layout.find(name)?.is_some() {
        let path = layout
            .find(name)?
            .map(|root| root.path.clone())
            .unwrap_or_default();
        return Err(ConfigError::ThreadExists {
            name: name.to_string(),
            path,
        }
        .into());
    }
    if let Some(profile) = profile {
        m.profile(profile)?;
    }
    // Before anything is created: a wrong id must leave nothing behind.
    let of_pile = match (pile, profile) {
        (Some(pile), Some(profile)) => Some(crate::pile::branch_of(
            m, profile, pile, dry_run, progress, runner,
        )?),
        _ => None,
    };
    let branch = of_pile.as_deref().or(branch);
    let root = create_root(m, layout, name, dry_run, progress, runner)?;
    if let Some(profile) = profile {
        let thread_m = if dry_run {
            m.clone()
        } else {
            thread::manifest(layout, &root)?
        };
        let mut planned_layout = layout.clone();
        planned_layout.roots.push(root.clone());
        let plan = up::plan_for(&thread_m, &root, profile, branch, base, runner)?;
        let plan = if dry_run {
            // The checkout does not exist yet: plan its paths from the current
            // manifest, which is what the new checkout will contain.
            crate::plan::ThreadPlan {
                devenv_dir: root.path.join(
                    plan.devenv_dir
                        .strip_prefix(&m.root)
                        .unwrap_or(&plan.devenv_dir),
                ),
                ..plan
            }
        } else {
            plan
        };
        up::materialize(
            &thread_m,
            &planned_layout,
            &plan,
            profile,
            dry_run,
            false,
            progress,
            runner,
        )?;
    }
    if !dry_run {
        println!("{}", root.path.display());
        progress.info(format!(
            "thread {name}: ready at {}; start it with `pot up <profile>` there",
            root.path.display()
        ));
    }
    Ok(())
}

/// Add the stack worktree for thread `name` at `<threads_dir>/<name>`.
///
/// The stack branch is `stack/<name>`, created from the primary checkout's
/// `HEAD` or checked out when it already exists. A dry run prints the git
/// command and returns the root it would make.
pub fn create_root(
    m: &Manifest,
    layout: &Layout,
    name: &str,
    dry_run: bool,
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<Root> {
    if !is_plain_name(name) {
        return Err(ConfigError::InvalidThread {
            name: name.to_string(),
        }
        .into());
    }
    if !layout.stack_repo {
        return Err(ConfigError::NotAStackRepo {
            root: layout.primary.clone(),
        }
        .into());
    }
    let dir = normalize(&m.threads_dir());
    if dir.starts_with(&layout.primary) {
        return Err(ConfigError::ThreadsDirInside {
            dir,
            primary: layout.primary.clone(),
        }
        .into());
    }
    let path = dir.join(name);
    if path.exists() {
        return Err(ConfigError::ThreadExists {
            name: name.to_string(),
            path,
        }
        .into());
    }

    let git_bin = exec::git_bin();
    let branch = format!("stack/{name}");
    let exists = git::branch_exists(runner, &git_bin, &layout.primary, &branch)?;
    let cmd = Cmd::new(git::worktree_add_argv(
        &git_bin,
        &layout.primary,
        &path,
        &branch,
        "HEAD",
        !exists,
    ));
    let root = Root {
        name: name.to_string(),
        path: path.clone(),
        primary: false,
        branch: Some(branch.clone()),
    };
    if dry_run {
        println!("{}", cmd.display());
        return Ok(root);
    }

    fs::create_dir_all(&dir).with_context(|| format!("cannot create {}", dir.display()))?;
    progress.info(format!(
        "thread {name}: creating its checkout of the stack at {} on {branch}",
        path.display()
    ));
    let output = progress.run(runner, &cmd, format!("thread {name}: git worktree add"))?;
    if !output.success() {
        bail!(
            "`{}` exited {}\n{}",
            cmd.display(),
            output.status,
            output.stderr_tail(20)
        );
    }
    let path = fs::canonicalize(&path).with_context(|| {
        format!(
            "`{}` reported success but {} does not exist",
            cmd.display(),
            path.display()
        )
    })?;
    Ok(Root { path, ..root })
}
