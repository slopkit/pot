//! `pot up`: materialize the thread, then hand the terminal to devenv.

use std::fs;
use std::io::Write;
use std::path::PathBuf;

use anyhow::{bail, Context, Result};

use crate::argv;
use crate::clone;
use crate::config::{is_plain_name, ConfigError, Manifest, WorktreeBackend};
use crate::devenv;
use crate::exec::{self, Cmd, Exec, Output, Runner};
use crate::git;
use crate::inputs;
use crate::layout::{Layout, Root};
use crate::new;
use crate::pile;
use crate::plan::{self, ThreadPlan, Worktree};
use crate::progress::Progress;
use crate::seed;
use crate::thread;

/// Materialize the thread, then exec `devenv … up` in its project directory.
///
/// The thread is `--thread <name>` (created under `threads_dir` when no
/// checkout has that name), else the checkout pot runs in. A thread root's
/// repos are linked worktrees of the canonical clones; the primary checkout's
/// are the canonical clones, switched to the thread branch. A dry run runs
/// only read-only git calls and prints the commands that would change
/// anything.
#[allow(clippy::too_many_arguments)]
pub fn up(
    m: &Manifest,
    layout: &Layout,
    profile: &str,
    thread: Option<&str>,
    branch: Option<&str>,
    base: Option<&str>,
    dry_run: bool,
    progress: &Progress,
    runner: &dyn Runner,
    exe: &dyn Exec,
) -> Result<()> {
    exec::require_git()?;
    // Before the first worktree: a host without devenv fetches it now, or
    // fails now. A dry run downloads nothing and names the devenv a real run
    // would use.
    let devenv = if dry_run {
        match devenv::locate(runner) {
            devenv::Found::Ready(devenv) => devenv.program,
            devenv::Found::Missing { .. } => devenv::fetched_path(env!("CARGO_PKG_VERSION"))
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "devenv".to_string()),
        }
    } else {
        devenv::ensure(progress, runner)?
    };
    let m_in = m;
    let (root, m) = target(m, layout, thread, dry_run, progress, runner)?;
    let plan = plan_for(&m, &root, profile, branch, base, runner)?;
    let total = materialize(&m, layout, &plan, profile, dry_run, true, progress, runner)?;

    // A dry run for a thread no checkout holds yet plans its profile at a path
    // that does not exist; the checkout it would create carries this one's.
    let profile_dir = if plan.devenv_dir.is_dir() {
        plan.devenv_dir.clone()
    } else {
        m_in.profile(profile)?.devenv_dir
    };
    let declared = inputs::read(&profile_dir)
        .with_context(|| format!("reading {}", profile_dir.join("devenv.yaml").display()))?;
    let unused: Vec<&str> = plan
        .worktrees
        .iter()
        .map(|w| w.repo.as_str())
        .filter(|repo| !declared.contains(*repo))
        .collect();
    if !unused.is_empty() {
        progress.info(format!(
            "not a devenv.yaml input, so devenv does not see it: {}",
            unused.join(", ")
        ));
    }

    let cmd = Cmd::new(argv::up_argv(&devenv, &plan, &declared)).with_cwd(plan.project_dir.clone());
    progress.phase(total, total, "devenv");
    if dry_run {
        println!("{}", cmd.display());
        return Ok(());
    }

    progress.info(format!(
        "starting thread {} in {} (profile {})",
        plan.thread,
        plan.project_dir.display(),
        plan.devenv_dir.display()
    ));
    progress.command(&cmd);
    progress.info("handing the terminal to devenv; its output follows");
    progress.finish();
    std::io::stdout().flush()?;
    exe.exec(&exec::non_interactive(cmd))
}

/// The checkout `up` acts on and the manifest it carries.
///
/// A named thread that no checkout holds is created first, as `pot new`
/// would; a dry run plans it at its future path with the current manifest.
pub(crate) fn target(
    m: &Manifest,
    layout: &Layout,
    thread: Option<&str>,
    dry_run: bool,
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<(Root, Manifest)> {
    let Some(name) = thread else {
        return Ok((layout.current().clone(), m.clone()));
    };
    if !is_plain_name(name) {
        return Err(ConfigError::InvalidThread {
            name: name.to_string(),
        }
        .into());
    }
    if let Some(root) = layout.find(name)? {
        let m = if root.path == m.root {
            m.clone()
        } else {
            thread::manifest(layout, root)?
        };
        return Ok((root.clone(), m));
    }
    let root = new::create_root(m, layout, name, dry_run, progress, runner)?;
    if dry_run {
        let mut planned = m.clone();
        planned.root = root.path.clone();
        for profile in planned.profiles.values_mut() {
            if let Ok(rel) = profile.devenv_dir.strip_prefix(&m.root) {
                profile.devenv_dir = root.path.join(rel);
            }
        }
        return Ok((root, planned));
    }
    let m = Manifest::load(&root.path)?.with_primary(&layout.primary);
    Ok((root, m))
}

/// Pick the thread branch and plan the thread.
pub(crate) fn plan_for(
    m: &Manifest,
    root: &Root,
    profile: &str,
    branch: Option<&str>,
    base: Option<&str>,
    runner: &dyn Runner,
) -> Result<ThreadPlan> {
    let resolved = m.profile(profile)?;
    let branch = match branch {
        Some(branch) => branch.to_string(),
        None => match existing_branch(root, &resolved.repos, runner)? {
            Some(branch) => branch,
            None => plan::default_branch(root, &m.stack.default_branch),
        },
    };
    plan::thread_plan(m, profile, root, &branch, base)
}

/// The branch the thread's existing repos already share, if any.
///
/// A thread root's repo worktree counts when its clone registers it; in the
/// primary checkout a clone counts when it is off its ref. Two different
/// branches are an error, because the thread branch must be one name.
fn existing_branch(
    root: &Root,
    repos: &[crate::config::ResolvedRepo],
    runner: &dyn Runner,
) -> Result<Option<String>> {
    let git_bin = exec::git_bin();
    let mut found: Vec<(String, String)> = Vec::new();
    for repo in repos {
        let path = root.path.join(&repo.clone_rel);
        if !clone::is_git_checkout(&repo.clone) || !path.is_dir() {
            continue;
        }
        let entries = git::worktrees(runner, &git_bin, &repo.clone)
            .with_context(|| format!("cannot list the worktrees of repo '{}'", repo.name))?;
        let Some(entry) = git::worktree_at(&entries, &path) else {
            continue;
        };
        let Some(branch) = entry.branch.clone() else {
            continue;
        };
        if root.primary && branch == repo.base_ref {
            continue;
        }
        found.push((repo.name.clone(), branch));
    }
    let mut names: Vec<&str> = found.iter().map(|(_, branch)| branch.as_str()).collect();
    names.sort();
    names.dedup();
    match names.as_slice() {
        [] => Ok(None),
        [one] => Ok(Some(one.to_string())),
        _ => bail!(
            "thread '{}' has repos on different branches: {}\nhint: check out one branch in every repo of the thread, or pass --branch",
            root.name,
            found
                .iter()
                .map(|(repo, branch)| format!("{repo} on {branch}"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// Create or resume every repo of the thread, then seed it. Returns the phase
/// count, so `up` can number the devenv phase after it.
///
/// For each repo, pot reads the canonical clone's worktree list: a worktree
/// already at the planned path is resumed without a call, a branch checked out
/// elsewhere stops the run, and otherwise the worktree is created, with a new
/// branch from the base or on the existing branch. Missing canonical clones
/// are reported (and created on a real run) first.
#[allow(clippy::too_many_arguments)]
pub(crate) fn materialize(
    m: &Manifest,
    layout: &Layout,
    plan: &ThreadPlan,
    profile: &str,
    dry_run: bool,
    devenv_phase: bool,
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<usize> {
    let git_bin = exec::git_bin();
    let twig = if m.stack.worktree_backend == WorktreeBackend::Twig && !plan.primary {
        exec::twig_cmd()?
    } else {
        Vec::new()
    };
    let backend = m.stack.worktree_backend;
    let mut materialized: Vec<&Worktree> = Vec::new();

    if !dry_run {
        require_profile(plan)?;
    }

    // One phase for the thread itself, one per repo, optionally one to seed
    // from another thread, one to hand off to devenv.
    let total =
        plan.worktrees.len() + 1 + usize::from(devenv_phase) + usize::from(plan.seed.is_some());
    progress.phase(
        1,
        total,
        format!(
            "thread \"{}\" on branch {} ({} repo(s))",
            plan.thread,
            plan.branch,
            plan.worktrees.len()
        ),
    );

    if plan.primary {
        switch_clones(m, plan, &git_bin, total, dry_run, progress, runner)?;
    } else {
        for (index, worktree) in plan.worktrees.iter().enumerate() {
            progress.phase(index + 2, total, format!("repo {}", worktree.repo));

            if !clone::is_git_checkout(&worktree.clone) {
                clone::ensure_repo(m, &worktree.repo, progress, runner, dry_run)?;
                if dry_run {
                    // The branch cannot exist in a clone that does not exist yet,
                    // so print the create form without asking git.
                    let create = create_cmd(
                        backend,
                        &git_bin,
                        &twig,
                        worktree,
                        &plan.branch,
                        &worktree.base,
                        true,
                    );
                    println!("{}", exec::shell_join(&create.argv));
                    continue;
                }
            }

            let list = Cmd::new(git::worktree_list_argv(&git_bin, &worktree.clone));
            let output = match progress.run(
                runner,
                &list,
                format!("repo {}: reading its worktrees", worktree.repo),
            ) {
                Ok(output) => output,
                Err(err) => return Err(spawn_failure(&list, &err, &materialized)),
            };
            if !output.success() {
                return Err(failure(&list, &output, &materialized));
            }
            let entries = git::parse_worktree_list(&output.stdout);

            if let Some(existing) = git::worktree_at(&entries, &worktree.path) {
                if existing.branch.as_deref() != Some(plan.branch.as_str()) {
                    return Err(detail_failure(
                        &list,
                        &materialized,
                        format!(
                            "{} is already a worktree on {}, not {}\n\
                             hint: pass the thread's branch with --branch, or remove the worktree",
                            worktree.path.display(),
                            existing.branch.as_deref().unwrap_or("a detached HEAD"),
                            plan.branch
                        ),
                    ));
                }
                if !dry_run {
                    progress.info(format!("repo {}: resuming {}", worktree.repo, plan.branch));
                    materialized.push(worktree);
                    println!("{} -> {}", worktree.repo, worktree.path.display());
                }
                continue;
            }
            if let Some(other) = entries
                .iter()
                .find(|entry| entry.branch.as_deref() == Some(plan.branch.as_str()))
            {
                return Err(detail_failure(
                    &list,
                    &materialized,
                    format!(
                        "branch {} is already checked out at {}\n\
                         hint: remove that worktree, or use a different thread or --branch",
                        plan.branch,
                        other.path.display()
                    ),
                ));
            }

            let exists = Cmd::new(git::branch_exists_argv(
                &git_bin,
                &worktree.clone,
                &plan.branch,
            ));
            let create = match git::branch_exists(runner, &git_bin, &worktree.clone, &plan.branch) {
                Ok(exists) => !exists,
                Err(err) => return Err(spawn_failure(&exists, &err, &materialized)),
            };
            let start = if create {
                match pile::start(
                    runner,
                    &git_bin,
                    &worktree.clone,
                    &plan.branch,
                    &worktree.base,
                ) {
                    Ok(start) => Some(start),
                    // It names the command itself.
                    Err(err) => bail!("{err:#}\n{}", made(&materialized)),
                }
            } else {
                None
            };
            let base = start
                .as_ref()
                .map_or(worktree.base.clone(), |start| start.from.clone());
            let cmd = create_cmd(
                backend,
                &git_bin,
                &twig,
                worktree,
                &plan.branch,
                &base,
                create,
            );

            if dry_run {
                if let Some(fetch) = start.as_ref().and_then(|start| start.fetch.as_ref()) {
                    println!("{}", fetch.display());
                }
                println!("{}", exec::shell_join(&cmd.argv));
                continue;
            }

            if let Some(start) = &start {
                fetch_start(start, &worktree.repo, &materialized, progress, runner)?;
            }
            progress.info(if create {
                format!(
                    "repo {}: creating {} from {}",
                    worktree.repo,
                    plan.branch,
                    // The manifest's own word for its ref reads better.
                    match &start {
                        Some(start) if start.fetch.is_some() => "the commits it has on its server",
                        _ => &worktree.base,
                    }
                )
            } else {
                format!("repo {}: checking out {}", worktree.repo, plan.branch)
            });
            if let Some(parent) = worktree.path.parent() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("cannot create {}", parent.display()))?;
            }
            let output = match progress.run(
                runner,
                &cmd,
                format!(
                    "repo {}: creating worktree at {}",
                    worktree.repo,
                    worktree.path.display()
                ),
            ) {
                Ok(output) => output,
                Err(err) => return Err(spawn_failure(&cmd, &err, &materialized)),
            };
            if !output.success() {
                return Err(failure(&cmd, &output, &materialized));
            }
            if !worktree.path.is_dir() {
                return Err(detail_failure(
                    &cmd,
                    &materialized,
                    format!(
                        "the command reported success but {} does not exist\n\
                         hint: run the command by hand to see its output",
                        worktree.path.display()
                    ),
                ));
            }

            if start.is_some_and(|start| start.track) {
                pile::track(runner, &git_bin, &worktree.clone, &plan.branch)?;
            }
            materialized.push(worktree);
            println!("{} -> {}", worktree.repo, worktree.path.display());
        }
    }

    if !dry_run {
        prepare_project(plan, profile)?;
    }

    if let Some(seed) = plan.seed.as_deref() {
        let index = plan.worktrees.len() + 2;
        seed_from(
            layout, plan, seed, &git_bin, index, total, dry_run, progress, runner,
        )?;
    }
    Ok(total)
}

/// The primary checkout's thread: each canonical clone is switched to the
/// thread branch, created from its ref when it does not exist yet.
fn switch_clones(
    m: &Manifest,
    plan: &ThreadPlan,
    git_bin: &str,
    total: usize,
    dry_run: bool,
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<()> {
    let mut materialized: Vec<&Worktree> = Vec::new();
    for (index, worktree) in plan.worktrees.iter().enumerate() {
        progress.phase(index + 2, total, format!("repo {}", worktree.repo));
        if !clone::is_git_checkout(&worktree.clone) {
            clone::ensure_repo(m, &worktree.repo, progress, runner, dry_run)?;
            if dry_run {
                let cmd = Cmd::new(git::switch_argv(
                    git_bin,
                    &worktree.clone,
                    &plan.branch,
                    Some(&worktree.base),
                ));
                println!("{}", cmd.display());
                continue;
            }
        }

        let entries = git::worktrees(runner, git_bin, &worktree.clone)
            .with_context(|| format!("cannot list the worktrees of repo '{}'", worktree.repo))?;
        let here = git::worktree_at(&entries, &worktree.clone);
        if here.and_then(|entry| entry.branch.as_deref()) == Some(plan.branch.as_str()) {
            if !dry_run {
                progress.info(format!("repo {}: resuming {}", worktree.repo, plan.branch));
                materialized.push(worktree);
                println!("{} -> {}", worktree.repo, worktree.path.display());
            }
            continue;
        }
        if let Some(other) = entries.iter().find(|entry| {
            entry.branch.as_deref() == Some(plan.branch.as_str())
                && !git::same_path(&entry.path, &worktree.clone)
        }) {
            return Err(detail_failure(
                &Cmd::new(git::worktree_list_argv(git_bin, &worktree.clone)),
                &materialized,
                format!(
                    "branch {} is already checked out at {}\n\
                     hint: that checkout holds the thread; work there, or pick another --branch",
                    plan.branch,
                    other.path.display()
                ),
            ));
        }

        let create = !git::branch_exists(runner, git_bin, &worktree.clone, &plan.branch)?;
        let start = if create {
            Some(pile::start(
                runner,
                git_bin,
                &worktree.clone,
                &plan.branch,
                &worktree.base,
            )?)
        } else {
            None
        };
        let cmd = Cmd::new(git::switch_argv(
            git_bin,
            &worktree.clone,
            &plan.branch,
            start.as_ref().map(|start| start.from.as_str()),
        ));
        if dry_run {
            if let Some(fetch) = start.as_ref().and_then(|start| start.fetch.as_ref()) {
                println!("{}", fetch.display());
            }
            println!("{}", cmd.display());
            continue;
        }
        if let Some(start) = &start {
            fetch_start(start, &worktree.repo, &materialized, progress, runner)?;
        }
        progress.info(format!(
            "repo {}: switching the canonical clone to {}",
            worktree.repo, plan.branch
        ));
        let output = progress.run(runner, &cmd, format!("repo {}: git switch", worktree.repo))?;
        if !output.success() {
            return Err(failure(&cmd, &output, &materialized));
        }
        if start.is_some_and(|start| start.track) {
            pile::track(runner, git_bin, &worktree.clone, &plan.branch)?;
        }
        materialized.push(worktree);
        println!("{} -> {}", worktree.repo, worktree.path.display());
    }
    Ok(())
}

/// Fetch the thread branch when its server already has it.
fn fetch_start(
    start: &pile::Start,
    repo: &str,
    materialized: &[&Worktree],
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<()> {
    let Some(fetch) = &start.fetch else {
        return Ok(());
    };
    let output = progress.run(runner, fetch, format!("repo {repo}: git fetch"))?;
    if !output.success() {
        return Err(failure(fetch, &output, materialized));
    }
    Ok(())
}

/// Copy one repo's gitignored files from the seed thread into this thread.
///
/// The source is the seed thread's worktree of the repo, at the same path
/// inside its checkout, used only when the repo's canonical clone registers it
/// as a worktree (the primary checkout's clone counts as its main worktree). A missing or foreign seed folder, an
/// unreadable listing, or a failed copy is a warning: the thread still starts,
/// just cold.
#[allow(clippy::too_many_arguments)]
fn seed_from(
    layout: &Layout,
    plan: &ThreadPlan,
    seed: &str,
    git_bin: &str,
    index: usize,
    total: usize,
    dry_run: bool,
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<()> {
    progress.phase(index, total, format!("seeding from thread \"{seed}\""));
    let seed_root = match layout.find(seed) {
        Ok(Some(root)) => root.path.clone(),
        Ok(None) => {
            progress.warn(format!(
                "no thread '{seed}' to seed from; the thread starts without the seed's files"
            ));
            return Ok(());
        }
        Err(err) => {
            progress.warn(format!(
                "{err:#}; the thread starts without the seed's files"
            ));
            return Ok(());
        }
    };

    for worktree in &plan.worktrees {
        let skip = |why: String| {
            progress.warn(format!(
                "repo {}: {why}; the thread starts without the seed's files",
                worktree.repo
            ))
        };
        if !clone::is_git_checkout(&worktree.clone) {
            skip(format!("no canonical clone to check thread {seed} against"));
            continue;
        }
        let Some(source) = seed_worktree_path(plan, worktree, &seed_root) else {
            skip(format!(
                "cannot derive the seed path from {}",
                worktree.path.display()
            ));
            continue;
        };
        if !source.is_dir() {
            skip(format!(
                "thread {seed} has no worktree at {}",
                source.display()
            ));
            continue;
        }

        let list = Cmd::new(git::worktree_list_argv(git_bin, &worktree.clone));
        let entries = match progress.run(
            runner,
            &list,
            format!("repo {}: looking for thread {seed}", worktree.repo),
        ) {
            Ok(output) if output.success() => git::parse_worktree_list(&output.stdout),
            Ok(output) => {
                skip(format!("cannot list worktrees (exit {})", output.status));
                continue;
            }
            Err(err) => {
                skip(format!("cannot list worktrees ({err:#})"));
                continue;
            }
        };
        if git::worktree_at(&entries, &source).is_none() {
            skip(format!(
                "{} is not a worktree of {}",
                source.display(),
                worktree.clone.display()
            ));
            continue;
        }

        if dry_run {
            println!(
                "# copy ignored files from {} to {}",
                exec::shell_quote(&source.display().to_string()),
                exec::shell_quote(&worktree.path.display().to_string())
            );
            continue;
        }

        let ignored = Cmd::new(git::ignored_argv(git_bin, &source));
        let candidates = match progress.run(
            runner,
            &ignored,
            format!(
                "repo {}: listing ignored files in thread {seed}",
                worktree.repo
            ),
        ) {
            Ok(output) if output.success() => git::parse_ignored(&output.stdout),
            Ok(output) => {
                skip(format!(
                    "`{}` exited {}\n{}",
                    ignored.display(),
                    output.status,
                    output.stderr_tail(10)
                ));
                continue;
            }
            Err(err) => {
                skip(format!("cannot list ignored files ({err:#})"));
                continue;
            }
        };

        let paths: Vec<std::path::PathBuf> = entries.iter().map(|e| e.path.clone()).collect();
        let filter = match seed::Filter::new(&source, &paths, &plan.copy_exclude) {
            Ok(filter) => filter,
            Err(err) => {
                skip(format!("{err:#}"));
                continue;
            }
        };
        progress.info(format!(
            "repo {}: copying ignored files from {}",
            worktree.repo,
            source.display()
        ));
        match seed::copy(&source, &worktree.path, &candidates, &filter) {
            Ok(report) => {
                progress.info(format!("repo {}: {}", worktree.repo, report.summary()));
                for error in &report.errors {
                    progress.warn(format!("repo {}: not copied: {error}", worktree.repo));
                }
            }
            Err(err) => skip(format!("{err:#}")),
        }
    }

    Ok(())
}

/// The seed thread's worktree at the same place in its checkout as this
/// thread's worktree is in this one.
fn seed_worktree_path(
    plan: &ThreadPlan,
    worktree: &Worktree,
    seed_root: &std::path::Path,
) -> Option<PathBuf> {
    let rel = worktree.path.strip_prefix(&plan.root).ok()?;
    Some(seed_root.join(rel))
}

/// The command that materializes one worktree, depending on the stack's
/// backend. Both produce an ordinary linked worktree of the canonical clone.
fn create_cmd(
    backend: WorktreeBackend,
    git_bin: &str,
    twig: &[String],
    worktree: &Worktree,
    branch: &str,
    base: &str,
    create: bool,
) -> Cmd {
    match backend {
        WorktreeBackend::Git => Cmd::new(git::worktree_add_argv(
            git_bin,
            &worktree.clone,
            &worktree.path,
            branch,
            base,
            create,
        )),
        WorktreeBackend::Twig => {
            Cmd::new(argv::twig_new_argv(twig, worktree, branch, base, create))
                .with_cwd(worktree.clone.clone())
        }
    }
}

/// Fail before the first worktree when the profile has no devenv project.
fn require_profile(plan: &ThreadPlan) -> Result<()> {
    if !plan.devenv_dir.is_dir() {
        return Err(ConfigError::ProfileIncomplete {
            dir: plan.devenv_dir.clone(),
            detail: "directory is missing".to_string(),
        }
        .into());
    }
    if !plan.devenv_dir.join("devenv.nix").is_file() {
        return Err(ConfigError::ProfileIncomplete {
            dir: plan.devenv_dir.clone(),
            detail: "has no devenv.nix".to_string(),
        }
        .into());
    }
    Ok(())
}

/// Create the per-thread devenv project and record which profile it belongs to.
///
/// The profile marker lets `pot clean` check whether the thread's process
/// manager is still running without asking for the profile again.
fn prepare_project(plan: &ThreadPlan, profile: &str) -> Result<()> {
    fs::create_dir_all(&plan.project_dir)
        .with_context(|| format!("cannot create {}", plan.project_dir.display()))?;
    fs::write(plan.project_dir.join("profile"), format!("{profile}\n")).with_context(|| {
        format!(
            "cannot write the profile marker in {}",
            plan.project_dir.display()
        )
    })
}

/// A subprocess that ran and failed: the command, what already exists, and the
/// stderr tail.
fn failure(cmd: &Cmd, output: &Output, materialized: &[&Worktree]) -> anyhow::Error {
    let tail = exec::stderr_tail(output);
    detail_failure(
        cmd,
        materialized,
        format!("exited {}\nstderr:\n{}", output.status, tail),
    )
}

/// A subprocess that could not be started at all.
fn spawn_failure(cmd: &Cmd, err: &anyhow::Error, materialized: &[&Worktree]) -> anyhow::Error {
    detail_failure(cmd, materialized, format!("could not run: {err:#}"))
}

/// The failure report: the command, the reason, and which repos exist.
fn detail_failure(cmd: &Cmd, materialized: &[&Worktree], detail: String) -> anyhow::Error {
    anyhow::anyhow!("`{}` {}\n{}", cmd.display(), detail, made(materialized))
}

/// Which repos exist, for the end of a failure report.
fn made(materialized: &[&Worktree]) -> String {
    let mut report = String::new();
    for worktree in materialized {
        report.push_str(&format!(
            "materialized {} -> {}\n",
            worktree.repo,
            worktree.path.display()
        ));
    }
    if report.is_empty() {
        report.push_str("materialized: none\n");
    }
    report
}
