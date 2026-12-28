//! `pot pull`: move the selected canonical refs to their origins, then replay
//! the thread worktrees that use those repos onto the new base.
//!
//! The command has four forms: the numbered picker, a profile, a profile and
//! one repo, and `--all`. Threads follow the selected repos, not the profile
//! argument: once a canonical ref moves, every thread that lists the repo must
//! replay, or it stays on a mixed set of bases. Everything is git, so `pull`
//! works without devenv.
//!
//! It refuses rather than overwrite local work. A dirty or mid-rebase
//! worktree, a dirty canonical clone on its ref, a clone on a detached HEAD,
//! and a local ref with commits not on `origin/<ref>` all stop the run;
//! nothing is autostashed, reset, or committed.
//!
//! A thread worktree on a detached HEAD is usually left over from a release
//! (an agent checked out the merge commit or the tag to look at it). When it
//! is clean and its commit is already on the thread's branch or on the repo's
//! ref, nothing can be lost: the replay switches it back to the thread's
//! branch first. Any other detached worktree skips its whole thread with a
//! warning, so one forgotten checkout does not block every other thread. A canonical clone that the
//! primary checkout's thread has switched to its thread branch keeps working:
//! its ref moves with `fetch . origin/<ref>:<ref>`, and the thread replays
//! like any other.

use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};

use anyhow::{bail, Result};

use crate::argv;
use crate::clone;
use crate::config::{ConfigError, Manifest};
use crate::exec::{self, Cmd, Output, Runner};
use crate::git;
use crate::layout::Layout;
use crate::pile;
use crate::plan;
use crate::progress::Progress;
use crate::thread;

/// Pull the selected repos and replay the threads that use them.
///
/// `profile`, `repo`, and `all` are the CLI form; with none of them the picker
/// runs on the terminal. The whole read-only preflight runs before the first
/// ref moves, in both a real and a dry run.
#[allow(clippy::too_many_arguments)]
pub fn pull(
    m: &Manifest,
    layout: &Layout,
    profile: Option<&str>,
    repo: Option<&str>,
    all: bool,
    dry_run: bool,
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<()> {
    let names = match profile {
        Some(profile) => select_in_profile(m, profile, repo)?,
        None if all => m.repos.keys().cloned().collect(),
        None => {
            if !std::io::stdin().is_terminal() {
                return Err(ConfigError::PullNeedsTerminal.into());
            }
            run_picker(m.repos.keys().cloned().collect(), progress)?
        }
    };

    if names.is_empty() {
        progress.info("nothing selected");
        return Ok(());
    }
    let selected = resolve(m, names)?;
    exec::require_git()?;

    let mut threads = thread_replays(m, layout, &selected, progress)?;
    preflight(&mut threads, progress, runner)?;

    let replay_steps: usize = threads
        .iter()
        .map(|thread| thread.repos.iter().filter(|repo| !repo.missing).count())
        .sum();
    let total = selected.len() + replay_steps;

    let pins = move_pins(m, &selected, dry_run, progress, runner, 1, total)?;

    let replayed = replay_threads(
        &threads,
        dry_run,
        progress,
        runner,
        selected.len() + 1,
        total,
    )?;

    if dry_run {
        return Ok(());
    }
    progress.info(format!(
        "{} pins updated, {} already current, {} threads replayed",
        pins.updated, pins.current, replayed
    ));
    if replayed == 0 {
        progress.info("no threads to replay");
    }
    Ok(())
}

/// One selected repo, with the ref pull moves it to.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Selected {
    name: String,
    clone: PathBuf,
    base_ref: String,
}

/// One selected repo inside one thread, plus the worktree pull replays.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RepoReplay {
    repo: Selected,
    worktree: PathBuf,
    /// The profile lists this repo for the thread but the directory is absent.
    missing: bool,
    /// The worktree is on a detached HEAD that is safe to leave: the replay
    /// switches it to this branch before it rebases.
    switch_to: Option<String>,
}

/// A thread that uses at least one selected repo.
#[derive(Debug, Clone)]
struct ThreadReplay {
    thread: String,
    /// The manifest the thread's checkout carries, for the running check.
    manifest: Manifest,
    project_dir: PathBuf,
    /// The branch the thread's worktrees should be on.
    branch: String,
    repos: Vec<RepoReplay>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct PinSummary {
    updated: usize,
    current: usize,
}

/// The repos of one profile, in profile order, or the one named repo.
fn select_in_profile(m: &Manifest, profile: &str, repo: Option<&str>) -> Result<Vec<String>> {
    let resolved = m.profile(profile)?;
    let names: Vec<String> = resolved
        .repos
        .iter()
        .map(|repo| repo.name.clone())
        .collect();
    match repo {
        None => Ok(names),
        Some(repo) if names.iter().any(|name| name == repo) => Ok(vec![repo.to_string()]),
        Some(repo) => Err(ConfigError::RepoNotInProfile {
            profile: profile.to_string(),
            repo: repo.to_string(),
            repos: names,
            manifest: m.root.join("pot.toml"),
        }
        .into()),
    }
}

/// Resolve repo names against the manifest and guard every base ref before git
/// sees it: the manifest is untrusted text, and a ref starting with `-` would
/// otherwise be read as a git option.
fn resolve(m: &Manifest, names: Vec<String>) -> Result<Vec<Selected>> {
    let mut selected = Vec::with_capacity(names.len());
    for name in names {
        let Some(entry) = m.repos.get(&name) else {
            bail!("no [repos.{name}] in {}", m.root.join("pot.toml").display());
        };
        check_ref(&name, &entry.base_ref)?;
        selected.push(Selected {
            name,
            clone: entry.clone.clone(),
            base_ref: entry.base_ref.clone(),
        });
    }
    Ok(selected)
}

fn check_ref(repo: &str, base_ref: &str) -> Result<()> {
    let bad = base_ref.is_empty()
        || base_ref.starts_with('-')
        || base_ref
            .chars()
            .any(|c| c.is_whitespace() || c.is_control());
    if bad {
        return Err(ConfigError::InvalidRef {
            repo: repo.to_string(),
            base_ref: base_ref.to_string(),
        }
        .into());
    }
    Ok(())
}

/// Discover the threads that use a selected repo: every checkout holding a
/// thread, with the profile marker in its `.pot/profile`.
///
/// A thread with no marker, a marker naming a profile its manifest no longer
/// declares, or a `pot.toml` that does not load is a warning and a skip. A
/// thread that lists none of the selected repos is skipped before any check.
fn thread_replays(
    m: &Manifest,
    layout: &Layout,
    selected: &[Selected],
    progress: &Progress,
) -> Result<Vec<ThreadReplay>> {
    let mut threads = Vec::new();
    for root in layout.threads() {
        let thread = root.name.clone();
        let Some(profile) = root.profile() else {
            progress.warn(format!(
                "thread {thread}: no profile marker; skipped (pot cannot tell which profile owns it)"
            ));
            continue;
        };
        let thread_m = if root.path == m.root {
            m.clone()
        } else {
            match thread::manifest(layout, root) {
                Ok(thread_m) => thread_m,
                Err(err) => {
                    progress.warn(format!(
                        "thread {thread}: cannot read its pot.toml ({err:#}); skipped"
                    ));
                    continue;
                }
            }
        };
        let Some(entry) = thread_m.profiles.get(&profile) else {
            progress.warn(format!(
                "thread {thread}: profile '{profile}' is not in the manifest; skipped"
            ));
            continue;
        };
        let repos: Vec<RepoReplay> = selected
            .iter()
            .filter(|repo| entry.repos.iter().any(|listed| listed == &repo.name))
            .filter_map(|repo| {
                let rel = &thread_m.repos.get(&repo.name)?.clone_rel;
                Some(RepoReplay {
                    repo: repo.clone(),
                    worktree: root.path.join(rel),
                    missing: false,
                    switch_to: None,
                })
            })
            .collect();
        if repos.is_empty() {
            continue;
        }
        let branch = plan::default_branch(root, &thread_m.stack.default_branch);
        threads.push(ThreadReplay {
            thread,
            project_dir: root.project_dir(),
            branch,
            manifest: thread_m,
            repos,
        });
    }
    Ok(threads)
}

/// Read-only preflight over every thread a selected repo touches.
///
/// A running process manager, a worktree already mid-rebase, and a dirty
/// worktree in a selected repo all stop the run before a ref moves. A missing
/// worktree is one warning and a per-repo skip, so the thread's other repos
/// still replay. A detached worktree is either marked for a switch back to
/// the thread's branch or skips its whole thread with a warning (see
/// `detached_plan`). State in an unselected repo is not checked.
fn preflight(
    threads: &mut Vec<ThreadReplay>,
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<()> {
    let mut skipped = Vec::new();
    for (index, thread) in threads.iter_mut().enumerate() {
        thread::ensure_not_running(
            &thread.manifest,
            &thread.thread,
            &thread.project_dir,
            "pulling",
            progress,
            runner,
        )?;

        for repo in thread.repos.iter_mut() {
            if !clone::is_git_checkout(&repo.worktree) {
                // `git -C <dir>` finds the enclosing repository when `<dir>`
                // has no `.git`, so a plain directory must not reach phase 2:
                // it would rebase the stack root's own checkout.
                if repo.worktree.is_dir() {
                    progress.warn(format!(
                        "repo {}: {} in thread {} is not a git worktree; skipped, run `pot up` to recreate it",
                        repo.repo.name,
                        repo.worktree.display(),
                        thread.thread
                    ));
                } else {
                    progress.warn(format!(
                        "repo {}: no worktree in thread {}; skipped, run `pot up` to create it",
                        repo.repo.name, thread.thread
                    ));
                }
                repo.missing = true;
            }
        }

        let live: Vec<&RepoReplay> = thread.repos.iter().filter(|repo| !repo.missing).collect();
        for repo in &live {
            if let Some(dir) = rebase_in_progress(&repo.worktree, progress, runner)? {
                let path = repo.worktree.display();
                bail!(
                    "repo {} in thread {} is mid-rebase at {}\nhint: run `git -C {path} rebase --continue` once the conflict is resolved, or `git -C {path} rebase --abort`, then retry `pot pull`\npreflight is read-only; nothing was pulled",
                    repo.repo.name,
                    thread.thread,
                    dir.display(),
                    path = path,
                );
            }
        }

        let mut skip = None;
        for repo in thread.repos.iter_mut().filter(|repo| !repo.missing) {
            if head_branch(&repo.worktree, progress, runner)? != "HEAD" {
                continue;
            }
            match detached_plan(repo, &thread.branch, progress, runner)? {
                Ok(()) => repo.switch_to = Some(thread.branch.clone()),
                Err(reason) => {
                    skip = Some(format!(
                        "thread {}: repo {} at {} is on a detached HEAD and {reason}; thread skipped, nothing in it was replayed\nhint: check out {} in {} (or commit the detached work to a branch), then run `pot pull` again",
                        thread.thread,
                        repo.repo.name,
                        repo.worktree.display(),
                        thread.branch,
                        repo.worktree.display(),
                    ));
                    break;
                }
            }
        }
        if let Some(message) = skip {
            progress.warn(message);
            skipped.push(index);
            continue;
        }

        let live: Vec<&RepoReplay> = thread.repos.iter().filter(|repo| !repo.missing).collect();
        let mut dirty = Vec::new();
        for repo in &live {
            if !is_clean(&repo.worktree, progress, runner)? {
                dirty.push(repo.repo.name.clone());
            }
        }
        if !dirty.is_empty() {
            bail!(
                "thread {} has dirty worktrees in selected repos: {}; nothing pulled\nhint: commit or stash the changes, or pull the repos the thread does not use\npreflight is read-only; nothing was pulled",
                thread.thread,
                dirty.join(", ")
            );
        }
    }
    for index in skipped.into_iter().rev() {
        threads.remove(index);
    }
    Ok(())
}

/// Whether a detached worktree can go back to the thread's branch without
/// losing anything: `Ok(())` when it can, else why not.
///
/// Safe means three things. The worktree is clean. The thread's branch
/// exists and no other worktree has it checked out, so `git switch` works.
/// The detached commit is reachable from the thread's branch, `origin/<ref>`,
/// or `<ref>`, so leaving it orphans nothing.
fn detached_plan(
    repo: &RepoReplay,
    branch: &str,
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<std::result::Result<(), String>> {
    let git = exec::git_bin();
    let path = &repo.worktree;

    if !is_clean(path, progress, runner)? {
        return Ok(Err("has local changes".to_string()));
    }
    if !git::branch_exists(runner, &git, path, branch)? {
        return Ok(Err(format!("the thread's branch {branch} does not exist")));
    }
    let entries = git::worktrees(runner, &git, path)?;
    if let Some(other) = entries
        .iter()
        .find(|entry| entry.branch.as_deref() == Some(branch) && !git::same_path(&entry.path, path))
    {
        return Ok(Err(format!(
            "{branch} is checked out at {}",
            other.path.display()
        )));
    }

    let base = &repo.repo.base_ref;
    let candidates = [
        format!("refs/heads/{branch}"),
        format!("refs/remotes/origin/{base}"),
        format!("refs/heads/{base}"),
    ];
    for full_ref in &candidates {
        if git::ref_exists(runner, &git, path, full_ref)?
            && git::is_ancestor(runner, &git, path, "HEAD", full_ref)?
        {
            return Ok(Ok(()));
        }
    }
    Ok(Err(format!("its commit is on neither {branch} nor {base}")))
}

/// Say when a clone would be pulled from another repository than the manifest
/// names, as after a move to another server. Only a warning: a clone may have
/// another origin on purpose, such as a fork.
fn warn_moved_origin(
    m: &Manifest,
    repo: &Selected,
    git: &str,
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<()> {
    let Some(entry) = m.repos.get(&repo.name) else {
        return Ok(());
    };
    if let Some(origin) = pile::moved_origin(runner, git, &repo.clone, &entry.url)? {
        progress.warn(format!(
            "repo {}: pulling from {}, but pot.toml names {}; when the repo moved, run `{}`",
            repo.name,
            pile::without_login(&origin),
            pile::without_login(&entry.url),
            pile::set_origin_hint(git, &repo.clone, &entry.url)
        ));
    }
    Ok(())
}

/// Phase 1: clone, check, fetch, and fast-forward each selected repo, in
/// selection order, before any thread is replayed.
fn move_pins(
    m: &Manifest,
    selected: &[Selected],
    dry_run: bool,
    progress: &Progress,
    runner: &dyn Runner,
    first: usize,
    total: usize,
) -> Result<PinSummary> {
    let git = exec::git_bin();
    let mut pins = PinSummary::default();
    let mut moved: Vec<String> = Vec::new();

    for (offset, repo) in selected.iter().enumerate() {
        progress.phase(first + offset, total, format!("repo {}", repo.name));

        let existed = clone::is_git_checkout(&repo.clone);
        let created = clone::ensure_repo(m, &repo.name, progress, runner, dry_run)?;

        let checkout = Cmd::new(argv::git_checkout_argv(&git, &repo.clone, &repo.base_ref));
        let fetch = Cmd::new(argv::git_fetch_argv(
            &git,
            &repo.clone,
            "origin",
            &repo.base_ref,
        ));
        let merge = Cmd::new(argv::git_merge_ff_only_argv(
            &git,
            &repo.clone,
            &format!("origin/{}", repo.base_ref),
        ));

        if dry_run && !existed {
            // The clone does not exist yet, so only the clone line it printed
            // and the mutating commands can be shown.
            println!("{}", checkout.display());
            println!("{}", fetch.display());
            println!("{}", merge.display());
            continue;
        }

        // A clone made just now has the manifest's address.
        if !created {
            warn_moved_origin(m, repo, &git, progress, runner)?;
        }

        if created {
            progress.info(format!(
                "repo {}: checking out {} from origin/{}",
                repo.name, repo.base_ref, repo.base_ref
            ));
            let output = progress.run(
                runner,
                &checkout,
                format!("repo {}: git checkout", repo.name),
            )?;
            if !output.success() {
                bail!(
                    "`{}` exited {}\nstderr:\n{}\nhint: the fresh clone could not check out {}; inspect {} by hand\n{}",
                    checkout.display(),
                    output.status,
                    stderr_tail(&output),
                    repo.base_ref,
                    repo.clone.display(),
                    already(&moved),
                );
            }
        }
        // A clone on another branch holds the primary checkout's thread: its
        // ref is not checked out, so it moves without touching the work tree,
        // and the thread's own changes are the preflight's business.
        let on_ref = if created {
            true
        } else {
            let head = head_branch(&repo.clone, progress, runner)?;
            if head == "HEAD" {
                bail!(
                    "repo {}: canonical clone {} is on a detached HEAD, not {}; nothing pulled for it\nhint: switch the canonical clone to {} or to a thread branch first\n{}",
                    repo.name,
                    repo.clone.display(),
                    repo.base_ref,
                    repo.base_ref,
                    already(&moved),
                );
            }
            head == repo.base_ref
        };
        let merge = if on_ref {
            merge
        } else {
            Cmd::new(git::fast_forward_ref_argv(
                &git,
                &repo.clone,
                &repo.base_ref,
            ))
        };

        if on_ref && !is_clean(&repo.clone, progress, runner)? {
            bail!(
                "repo {}: canonical clone {} has local changes; nothing pulled\nhint: commit, stash, or discard the changes in the canonical clone first\n{}",
                repo.name,
                repo.clone.display(),
                already(&moved),
            );
        }

        if dry_run {
            // No fetch, so the local-commit check reads the last fetched
            // origin. It still fails where the real run would.
            let ahead = rev_count(
                &repo.clone,
                &format!("origin/{}..{}", repo.base_ref, repo.base_ref),
                progress,
                runner,
            )?;
            if ahead > 0 {
                bail!(
                    "repo {}: {ahead} commit(s) on {} are not on origin/{}; nothing pulled for it\nhint: move them into a thread, or reset the canonical clone deliberately\n{}",
                    repo.name,
                    repo.base_ref,
                    repo.base_ref,
                    already(&moved),
                );
            }
            println!("{}", fetch.display());
            println!("{}", merge.display());
            continue;
        }

        progress.info(format!(
            "repo {}: fetching origin {}",
            repo.name, repo.base_ref
        ));
        let output = progress.run(runner, &fetch, format!("repo {}: git fetch", repo.name))?;
        if !output.success() {
            bail!(
                "`{}` exited {}\nstderr:\n{}\nhint: check `origin` and the {} branch for repo {}\n{}",
                fetch.display(),
                output.status,
                stderr_tail(&output),
                repo.base_ref,
                repo.name,
                already(&moved),
            );
        }

        let ahead = rev_count(
            &repo.clone,
            &format!("origin/{}..{}", repo.base_ref, repo.base_ref),
            progress,
            runner,
        )?;
        if ahead > 0 {
            bail!(
                "repo {}: {ahead} commit(s) on {} are not on origin/{}; nothing pulled for it\nhint: move them into a thread, or reset the canonical clone deliberately\n{}",
                repo.name,
                repo.base_ref,
                repo.base_ref,
                already(&moved),
            );
        }

        let behind = rev_count(
            &repo.clone,
            &format!("{}..origin/{}", repo.base_ref, repo.base_ref),
            progress,
            runner,
        )?;

        progress.info(format!(
            "repo {}: fast-forwarding {} to origin/{}",
            repo.name, repo.base_ref, repo.base_ref
        ));
        let output = progress.run(
            runner,
            &merge,
            format!("repo {}: fast-forward {}", repo.name, repo.base_ref),
        )?;
        if !output.success() {
            bail!(
                "`{}` exited {}\nstderr:\n{}\nhint: move the local commits on {} into a thread, or reset the canonical clone deliberately\n{}",
                merge.display(),
                output.status,
                stderr_tail(&output),
                repo.base_ref,
                already(&moved),
            );
        }

        if behind > 0 {
            pins.updated += 1;
            moved.push(repo.name.clone());
        } else {
            pins.current += 1;
        }
    }
    Ok(pins)
}

/// Phase 2: rebase each qualifying worktree onto the local ref phase 1 moved.
/// Stop at the first failure and report what already replayed.
fn replay_threads(
    threads: &[ThreadReplay],
    dry_run: bool,
    progress: &Progress,
    runner: &dyn Runner,
    first: usize,
    total: usize,
) -> Result<usize> {
    let git = exec::git_bin();
    let mut index = first;
    let mut replayed: Vec<String> = Vec::new();
    let mut threads_replayed = 0;

    for thread in threads {
        let mut any = false;
        for repo in thread.repos.iter().filter(|repo| !repo.missing) {
            progress.phase(
                index,
                total,
                format!("thread {} repo {}", thread.thread, repo.repo.name),
            );
            index += 1;

            if let Some(branch) = &repo.switch_to {
                let switch = Cmd::new(git::switch_argv(&git, &repo.worktree, branch, None));
                if dry_run {
                    println!("{}", switch.display());
                } else {
                    progress.info(format!(
                        "thread {}: {} was on a detached HEAD; switching it back to {branch}",
                        thread.thread, repo.repo.name
                    ));
                    let output = progress.run(
                        runner,
                        &switch,
                        format!(
                            "thread {} repo {}: git switch",
                            thread.thread, repo.repo.name
                        ),
                    )?;
                    if !output.success() {
                        bail!(
                            "repo {} in thread {} failed to switch back to {branch}\ncommand: {}\nstderr:\n{}\n{}",
                            repo.repo.name,
                            thread.thread,
                            switch.display(),
                            stderr_tail(&output),
                            if replayed.is_empty() {
                                "replayed: none".to_string()
                            } else {
                                format!("replayed: {}", replayed.join(", "))
                            },
                        );
                    }
                }
            }

            let cmd = Cmd::new(argv::git_rebase_argv(
                &git,
                &repo.worktree,
                &repo.repo.base_ref,
            ));
            if dry_run {
                println!("{}", cmd.display());
                continue;
            }

            progress.info(format!(
                "thread {}: replaying {} onto {}",
                thread.thread, repo.repo.name, repo.repo.base_ref
            ));
            let output = progress.run(
                runner,
                &cmd,
                format!(
                    "thread {} repo {}: git rebase",
                    thread.thread, repo.repo.name
                ),
            )?;
            if !output.success() {
                let mid = rebase_in_progress(&repo.worktree, progress, runner)?;
                return Err(rebase_failure(
                    &thread.thread,
                    repo,
                    &cmd,
                    &output,
                    mid.as_deref(),
                    &replayed,
                ));
            }
            replayed.push(format!("{}/{}", thread.thread, repo.repo.name));
            any = true;
        }
        if any {
            threads_replayed += 1;
        }
    }
    Ok(threads_replayed)
}

fn rebase_failure(
    thread: &str,
    repo: &RepoReplay,
    cmd: &Cmd,
    output: &Output,
    mid_rebase: Option<&Path>,
    replayed: &[String],
) -> anyhow::Error {
    let path = repo.worktree.display();
    let state = match mid_rebase {
        Some(dir) => format!(
            "state: mid-rebase at {}\nhint: resolve the conflict, then `git -C {path} rebase --continue`, or `git -C {path} rebase --abort`",
            dir.display()
        ),
        None => format!("state: not mid-rebase; inspect {path} and run the command by hand"),
    };
    let done = if replayed.is_empty() {
        "replayed: none".to_string()
    } else {
        format!("replayed: {}", replayed.join(", "))
    };
    anyhow::anyhow!(
        "repo {} in thread {} failed to rebase onto {}\ncommand: {}\nstderr:\n{}\n{}\n{}",
        repo.repo.name,
        thread,
        repo.repo.base_ref,
        cmd.display(),
        stderr_tail(output),
        state,
        done,
    )
}

/// The branch checked out at `path`, or `HEAD` when it is detached.
fn head_branch(path: &Path, progress: &Progress, runner: &dyn Runner) -> Result<String> {
    let cmd = Cmd::new(argv::git_head_argv(&exec::git_bin(), path));
    let stdout = read_only(
        progress,
        runner,
        &cmd,
        format!("{}: reading HEAD", path.display()),
    )?;
    Ok(stdout.trim().to_string())
}

/// True when `path` has no staged, unstaged, or untracked changes.
fn is_clean(path: &Path, progress: &Progress, runner: &dyn Runner) -> Result<bool> {
    let cmd = Cmd::new(argv::git_status_argv(&exec::git_bin(), path));
    let stdout = read_only(
        progress,
        runner,
        &cmd,
        format!("{}: checking for local changes", path.display()),
    )?;
    Ok(stdout.trim().is_empty())
}

/// The commit count in a `git rev-list --count <range>` result.
fn rev_count(clone: &Path, range: &str, progress: &Progress, runner: &dyn Runner) -> Result<u64> {
    let cmd = Cmd::new(argv::git_rev_list_count_argv(
        &exec::git_bin(),
        clone,
        range,
    ));
    let stdout = read_only(
        progress,
        runner,
        &cmd,
        format!("{}: counting commits in {range}", clone.display()),
    )?;
    stdout.trim().parse().map_err(|_| {
        anyhow::anyhow!(
            "`{}` printed '{}', not a commit count",
            cmd.display(),
            stdout.trim()
        )
    })
}

/// The rebase directory git would use, when it exists. `rev-parse --git-path`
/// always prints a path, so the filesystem decides whether a rebase is in
/// progress.
fn rebase_in_progress(
    path: &Path,
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<Option<PathBuf>> {
    let git = exec::git_bin();
    for name in ["rebase-merge", "rebase-apply"] {
        let cmd = Cmd::new(argv::git_path_argv(&git, path, name));
        let stdout = read_only(
            progress,
            runner,
            &cmd,
            format!("{}: checking for a rebase in progress", path.display()),
        )?;
        let printed = stdout.trim();
        if printed.is_empty() {
            continue;
        }
        let reported = Path::new(printed);
        let candidate = if reported.is_absolute() {
            reported.to_path_buf()
        } else {
            path.join(reported)
        };
        if candidate.exists() {
            return Ok(Some(candidate));
        }
    }
    Ok(None)
}

/// Run one read-only git command and return its stdout; a nonzero exit is an
/// error naming the command and its stderr.
fn read_only(progress: &Progress, runner: &dyn Runner, cmd: &Cmd, label: String) -> Result<String> {
    let output = progress.run(runner, cmd, label)?;
    if !output.success() {
        bail!(
            "`{}` exited {}\nstderr:\n{}",
            cmd.display(),
            output.status,
            stderr_tail(&output)
        );
    }
    Ok(output.stdout)
}

fn stderr_tail(output: &Output) -> String {
    let tail = output.stderr_tail(20);
    if tail.trim().is_empty() {
        "<no stderr>".to_string()
    } else {
        tail
    }
}

/// What phase 1 already moved, for a failure report.
fn already(moved: &[String]) -> String {
    if moved.is_empty() {
        "pins moved: none".to_string()
    } else {
        format!("pins already updated: {}", moved.join(", "))
    }
}

/// One step of the numbered checklist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickerStep {
    Toggled,
    Confirmed(Vec<String>),
}

/// Why an input line was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickError {
    NotANumber,
    OutOfRange(usize),
}

impl std::fmt::Display for PickError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PickError::NotANumber => write!(f, "expected numbers from the list"),
            PickError::OutOfRange(row) => write!(f, "no row {row} in the list"),
        }
    }
}

/// The picker's state and its pure toggle logic, separate from terminal I/O.
///
/// Row 1 is `ALL`; rows 2.. are the repos in name order. `ALL` is derived from
/// the repo rows on every line, so it can never disagree with them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picker {
    repos: Vec<String>,
    selected: Vec<bool>,
}

impl Picker {
    pub fn new(repos: Vec<String>) -> Picker {
        Picker {
            selected: vec![true; repos.len()],
            repos,
        }
    }

    /// True when every repo is selected.
    pub fn all_selected(&self) -> bool {
        self.selected.iter().all(|selected| *selected)
    }

    pub fn is_selected(&self, repo: &str) -> bool {
        self.repos
            .iter()
            .position(|name| name == repo)
            .map(|index| self.selected[index])
            .unwrap_or(false)
    }

    /// The selected repos, in name order.
    pub fn chosen(&self) -> Vec<String> {
        self.repos
            .iter()
            .zip(&self.selected)
            .filter(|(_, selected)| **selected)
            .map(|(repo, _)| repo.clone())
            .collect()
    }

    /// The checklist as the user sees it, ending with the prompt.
    pub fn render(&self) -> String {
        let mut out = String::from("Select repositories to pull:\n");
        out.push_str(&format!("  1) [{}] ALL\n", mark(self.all_selected())));
        for (index, repo) in self.repos.iter().enumerate() {
            out.push_str(&format!(
                "  {}) [{}] {repo}\n",
                index + 2,
                mark(self.selected[index])
            ));
        }
        out.push_str("Toggle numbers (space or comma separated), Enter to confirm:\n");
        out
    }

    /// Apply one input line. A blank line confirms; every other line toggles
    /// the numbered rows it names.
    pub fn apply(&mut self, line: &str) -> Result<PickerStep, PickError> {
        let line = line.trim();
        if line.is_empty() {
            return Ok(PickerStep::Confirmed(self.chosen()));
        }
        let mut rows = Vec::new();
        for token in line
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|token| !token.is_empty())
        {
            let row: usize = token.parse().map_err(|_| PickError::NotANumber)?;
            if row == 0 || row > self.repos.len() + 1 {
                return Err(PickError::OutOfRange(row));
            }
            rows.push(row);
        }
        for row in rows {
            if row == 1 {
                let select = !self.all_selected();
                self.selected.iter_mut().for_each(|slot| *slot = select);
            } else {
                let index = row - 2;
                self.selected[index] = !self.selected[index];
            }
        }
        Ok(PickerStep::Toggled)
    }
}

fn mark(selected: bool) -> char {
    if selected {
        'x'
    } else {
        ' '
    }
}

/// Read toggle lines from stdin until the user confirms or ends the input.
///
/// EOF and an empty confirmation both cancel: no repos, no refs moved.
fn run_picker(repos: Vec<String>, progress: &Progress) -> Result<Vec<String>> {
    let mut picker = Picker::new(repos);
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    loop {
        eprint!("{}", picker.render());
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        if input.read_line(&mut line)? == 0 {
            eprintln!();
            return Ok(Vec::new());
        }
        match picker.apply(&line) {
            Ok(PickerStep::Confirmed(chosen)) => return Ok(chosen),
            Ok(PickerStep::Toggled) => continue,
            Err(err) => progress.warn(format!(
                "{err}; enter numbers from the list, or a blank line to confirm"
            )),
        }
    }
}
