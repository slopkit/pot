//! `pot migrate`: move threads from `threads/<thread>` into checkouts.
//!
//! The old layout kept every thread of a checkout under `threads/` and
//! `.pot/threads/`. Each thread now has a checkout of its own (ADR 0002).
//! Migration keeps every branch name, commit, and uncommitted change: repo
//! worktrees move with `git worktree move`, a canonical clone that lives
//! outside the primary checkout is renamed into it and repaired with
//! `git worktree repair`, and the thread's devenv data moves with it. The
//! whole plan is checked read-only before the first move.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use crate::config::{ConfigError, Manifest};
use crate::exec::{self, Cmd, Runner};
use crate::git;
use crate::layout::{self, Layout, Legacy, Root};
use crate::new;
use crate::progress::Progress;
use crate::thread;

/// Where one legacy thread goes.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Target {
    /// The checkout that already holds it becomes its thread root.
    InPlace(PathBuf),
    /// The primary checkout keeps it: its clones switch to the thread branch.
    Primary(PathBuf),
    /// A new checkout under `threads_dir`.
    NewRoot(PathBuf),
}

impl Target {
    fn root(&self) -> &Path {
        match self {
            Target::InPlace(path) | Target::Primary(path) | Target::NewRoot(path) => path,
        }
    }
}

/// One repo worktree of a legacy thread.
#[derive(Debug, Clone)]
struct RepoMove {
    repo: String,
    from: PathBuf,
    to: PathBuf,
    /// The canonical clone after migration, in the primary checkout.
    clone: PathBuf,
    branch: Option<String>,
}

/// A canonical clone found outside the primary checkout.
#[derive(Debug, Clone)]
struct CloneMove {
    repo: String,
    from: PathBuf,
    to: PathBuf,
}

#[derive(Debug, Clone)]
struct ThreadMove {
    legacy: Legacy,
    target: Target,
    repos: Vec<RepoMove>,
}

/// Plan, check, and run the migration of every legacy thread.
pub fn migrate(
    m: &Manifest,
    layout: &Layout,
    keep: Option<&str>,
    dry_run: bool,
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<()> {
    let legacy = layout.legacy();
    if legacy.is_empty() {
        progress.info("no threads in the old layout; nothing to migrate");
        return Ok(());
    }
    exec::require_git()?;
    if let Some(keep) = keep {
        let matches = legacy.iter().filter(|thread| thread.name == keep).count();
        if matches != 1 {
            bail!(
                "--keep {keep} matches {matches} threads in the old layout; name one of: {}",
                names(&legacy)
            );
        }
    }

    let mut clones: Vec<CloneMove> = Vec::new();
    let mut threads: Vec<ThreadMove> = Vec::new();
    for root in &layout.roots {
        let here: Vec<&Legacy> = legacy.iter().filter(|l| l.root == root.path).collect();
        if here.is_empty() {
            continue;
        }
        let root_m = if root.path == m.root {
            m.clone()
        } else {
            thread::manifest(layout, root)?
        };
        let in_place = choose_in_place(root, &root_m, &here, keep)?;
        for thread in here {
            let target = if in_place.as_deref() == Some(thread.name.as_str()) {
                if root.primary {
                    Target::Primary(root.path.clone())
                } else {
                    Target::InPlace(root.path.clone())
                }
            } else {
                Target::NewRoot(m.threads_dir().join(&thread.name))
            };
            let repos = plan_repos(layout, &root_m, thread, &target, &mut clones)?;
            thread::ensure_not_running(
                &root_m,
                &thread.name,
                &thread.project_dir(),
                "migrating",
                progress,
                runner,
            )?;
            threads.push(ThreadMove {
                legacy: thread.clone(),
                target,
                repos,
            });
        }
    }
    check(m, layout, &threads, &clones, progress, runner)?;

    for clone in &clones {
        move_clone(clone, dry_run, progress, runner)?;
    }
    for thread in &threads {
        move_thread(m, layout, thread, dry_run, progress, runner)?;
    }
    if !dry_run {
        for root in &layout.roots {
            remove_if_empty(&root.path.join("threads"));
            remove_if_empty(&root.path.join(".pot/threads"));
        }
        for thread in &threads {
            progress.info(format!(
                "thread {}: now at {}",
                thread.legacy.name,
                thread.target.root().display()
            ));
        }
    }
    Ok(())
}

/// The legacy thread that stays in `root`, if any.
///
/// A thread root that holds exactly one legacy thread and no repo worktrees of
/// its own keeps it. With several, `--keep` must name the one that stays. The
/// primary checkout keeps only the thread `--keep` names, because keeping it
/// switches the canonical clones to its branch.
fn choose_in_place(
    root: &Root,
    m: &Manifest,
    threads: &[&Legacy],
    keep: Option<&str>,
) -> Result<Option<String>> {
    let kept = keep.filter(|name| threads.iter().any(|thread| thread.name == *name));
    if root.primary {
        return Ok(kept.map(str::to_string));
    }
    let own = m
        .repos
        .values()
        .any(|repo| root.path.join(&repo.clone_rel).join(".git").is_file());
    if let Some(name) = kept {
        if own {
            bail!(
                "--keep {name}: {} already holds repo worktrees of its own thread, so {name} cannot stay there",
                root.path.display()
            );
        }
        return Ok(Some(name.to_string()));
    }
    match threads {
        [one] if !own => Ok(Some(one.name.clone())),
        [_] => Ok(None),
        many => Err(ConfigError::MigrateNeedsKeep {
            root: root.path.clone(),
            threads: many.iter().map(|thread| thread.name.clone()).collect(),
        }
        .into()),
    }
}

/// Every repo worktree of one legacy thread, and the canonical clones that
/// must move into the primary checkout first.
fn plan_repos(
    layout: &Layout,
    m: &Manifest,
    thread: &Legacy,
    target: &Target,
    clones: &mut Vec<CloneMove>,
) -> Result<Vec<RepoMove>> {
    let mut repos = Vec::new();
    let Ok(entries) = fs::read_dir(thread.dir()) else {
        return Ok(repos);
    };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| entry.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .map(|entry| entry.path())
        .collect();
    dirs.sort();

    for from in dirs {
        let repo = from
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let Some(entry) = m.repos.get(&repo) else {
            bail!(
                "{} is not a repo of {}; move or remove it, then retry `pot migrate`",
                from.display(),
                m.root.join("pot.toml").display()
            );
        };
        let dot_git = from.join(".git");
        if !dot_git.is_file() {
            bail!(
                "{} is not a linked git worktree; move or remove it, then retry `pot migrate`",
                from.display()
            );
        }
        let admin = admin_dir(&from)?;
        let common = layout::common_dir(&from, &dot_git)?;
        let found = layout::main_worktree(&common)?;
        let expected = layout.primary.join(&entry.clone_rel);
        if !git::same_path(&found, &expected) {
            if expected.join(".git").exists() {
                bail!(
                    "repo {repo}: thread {} uses the clone at {}, but the primary checkout has its own clone at {}\nhint: push the thread's branch from one clone to the other and recreate the worktree, then retry `pot migrate`",
                    thread.name,
                    found.display(),
                    expected.display()
                );
            }
            if !clones.iter().any(|clone| clone.from == found) {
                clones.push(CloneMove {
                    repo: repo.clone(),
                    from: found.clone(),
                    to: expected.clone(),
                });
            }
        }
        for state in ["rebase-merge", "rebase-apply"] {
            if admin.join(state).exists() {
                bail!(
                    "repo {repo} in thread {} is mid-rebase; finish or abort it, then retry `pot migrate`",
                    thread.name
                );
            }
        }
        if from.join(".gitmodules").exists() {
            bail!(
                "repo {repo} in thread {} has submodules, which `git worktree move` refuses; move {} by hand",
                thread.name,
                from.display()
            );
        }
        repos.push(RepoMove {
            repo,
            to: target.root().join(&entry.clone_rel),
            from,
            clone: expected,
            branch: layout::head_branch(&admin.join("HEAD")),
        });
    }
    Ok(repos)
}

/// The read-only checks: every target free, every move on one filesystem,
/// unique new checkout names, and clean worktrees for a thread the primary
/// checkout keeps.
fn check(
    m: &Manifest,
    layout: &Layout,
    threads: &[ThreadMove],
    clones: &[CloneMove],
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<()> {
    let git_bin = exec::git_bin();
    for clone in clones {
        if clone.to.exists() {
            bail!(
                "repo {}: cannot move its canonical clone to {}, which already exists",
                clone.repo,
                clone.to.display()
            );
        }
        same_device(&clone.from, &clone.to)?;
    }

    let mut new_roots: Vec<&Path> = Vec::new();
    for thread in threads {
        match &thread.target {
            Target::NewRoot(path) => {
                if path.exists() || layout.find(&thread.legacy.name)?.is_some() {
                    return Err(ConfigError::ThreadExists {
                        name: thread.legacy.name.clone(),
                        path: path.clone(),
                    }
                    .into());
                }
                if new_roots.contains(&path.as_path()) {
                    bail!(
                        "two threads named {} would move to {}; rename one first",
                        thread.legacy.name,
                        path.display()
                    );
                }
                new_roots.push(path);
                if !layout.stack_repo {
                    return Err(ConfigError::NotAStackRepo {
                        root: layout.primary.clone(),
                    }
                    .into());
                }
                let dir = crate::config::normalize(&m.threads_dir());
                if dir.starts_with(&layout.primary) {
                    return Err(ConfigError::ThreadsDirInside {
                        dir,
                        primary: layout.primary.clone(),
                    }
                    .into());
                }
            }
            Target::InPlace(root) | Target::Primary(root) => {
                for name in ["profile", "devenv.lock", ".devenv"] {
                    let path = root.join(".pot").join(name);
                    if path.exists() {
                        bail!(
                            "thread {}: {} already exists, so its devenv data cannot move there",
                            thread.legacy.name,
                            path.display()
                        );
                    }
                }
            }
        }

        for repo in &thread.repos {
            same_device(&repo.from, &repo.to)?;
            if let Target::Primary(_) = thread.target {
                for path in [&repo.from, &repo.clone] {
                    if !git::changes(runner, &git_bin, path)?.dirty() {
                        continue;
                    }
                    bail!(
                        "thread {} stays in the primary checkout, but {} has local changes; commit or stash them, then retry `pot migrate`",
                        thread.legacy.name,
                        path.display()
                    );
                }
                continue;
            }
            let moving_clone = clones.iter().any(|clone| clone.from == repo.to);
            if repo.to.exists() && !moving_clone {
                bail!(
                    "thread {}: cannot move {} to {}, which already exists",
                    thread.legacy.name,
                    repo.from.display(),
                    repo.to.display()
                );
            }
        }
        let state = thread.legacy.project_dir();
        if state.exists() {
            same_device(&state, thread.target.root())?;
        }
    }
    progress.info(format!(
        "{} thread(s) to migrate, {} canonical clone(s) to move",
        threads.len(),
        clones.len()
    ));
    Ok(())
}

/// Rename a canonical clone into the primary checkout and reconnect its linked
/// worktrees, which still point at the old place.
fn move_clone(
    clone: &CloneMove,
    dry_run: bool,
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<()> {
    let linked = linked_worktrees(&clone.from);
    let repair = Cmd::new(git::worktree_repair_argv(
        &exec::git_bin(),
        &clone.to,
        &linked,
    ));
    if dry_run {
        println!("{}", shell(&["mv", &disp(&clone.from), &disp(&clone.to)]));
        println!("{}", repair.display());
        return Ok(());
    }
    progress.info(format!(
        "repo {}: moving its canonical clone from {} into the primary checkout",
        clone.repo,
        clone.from.display()
    ));
    if let Some(parent) = clone.to.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("cannot create {}", parent.display()))?;
    }
    fs::rename(&clone.from, &clone.to).with_context(|| {
        format!(
            "cannot move {} to {}",
            clone.from.display(),
            clone.to.display()
        )
    })?;
    run(
        &repair,
        format!("repo {}: git worktree repair", clone.repo),
        progress,
        runner,
    )
}

fn move_thread(
    m: &Manifest,
    layout: &Layout,
    thread: &ThreadMove,
    dry_run: bool,
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<()> {
    let git_bin = exec::git_bin();
    let name = &thread.legacy.name;
    if let Target::NewRoot(_) = thread.target {
        new::create_root(m, layout, name, dry_run, progress, runner)?;
    }

    for repo in &thread.repos {
        if let Target::Primary(_) = thread.target {
            let remove = Cmd::new(git::worktree_remove_argv(&git_bin, &repo.clone, &repo.from));
            let Some(branch) = repo.branch.as_deref() else {
                bail!(
                    "thread {name}: {} is on a detached HEAD, so the primary checkout cannot take it over",
                    repo.from.display()
                );
            };
            let switch = Cmd::new(git::switch_argv(&git_bin, &repo.clone, branch, None));
            if dry_run {
                println!("{}", remove.display());
                println!("{}", switch.display());
                continue;
            }
            run(
                &remove,
                format!("thread {name} repo {}: removing the worktree", repo.repo),
                progress,
                runner,
            )?;
            run(
                &switch,
                format!("thread {name} repo {}: git switch {branch}", repo.repo),
                progress,
                runner,
            )?;
            continue;
        }

        let mv = Cmd::new(git::worktree_move_argv(
            &git_bin,
            &repo.clone,
            &repo.from,
            &repo.to,
        ));
        if dry_run {
            println!("{}", mv.display());
            continue;
        }
        if let Some(parent) = repo.to.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("cannot create {}", parent.display()))?;
        }
        run(
            &mv,
            format!("thread {name} repo {}: git worktree move", repo.repo),
            progress,
            runner,
        )?;
    }

    move_state(thread, dry_run, progress)?;
    if !dry_run {
        remove_if_empty(&thread.legacy.dir());
    }
    Ok(())
}

/// Move the thread's devenv data: the profile marker, `devenv.lock`, and
/// `.devenv/state` (process data such as databases). The rest of `.devenv`
/// holds links to the old place and is rebuilt on the next `pot up`.
fn move_state(thread: &ThreadMove, dry_run: bool, progress: &Progress) -> Result<()> {
    let from = thread.legacy.project_dir();
    let to = thread.target.root().join(".pot");
    let items = [
        (from.join("profile"), to.join("profile")),
        (from.join("devenv.lock"), to.join("devenv.lock")),
        (from.join(".devenv/state"), to.join(".devenv/state")),
    ];
    for (source, dest) in &items {
        if !source.exists() {
            continue;
        }
        if dry_run {
            println!("{}", shell(&["mv", &disp(source), &disp(dest)]));
            continue;
        }
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("cannot create {}", parent.display()))?;
        }
        fs::rename(source, dest)
            .with_context(|| format!("cannot move {} to {}", source.display(), dest.display()))?;
    }
    if dry_run {
        if from.exists() {
            println!("{}", shell(&["rm", "-rf", &disp(&from)]));
        }
        return Ok(());
    }
    if from.exists() {
        if let Err(err) = fs::remove_dir_all(&from) {
            progress.warn(format!(
                "thread {}: cannot remove {} ({err}); remove it by hand",
                thread.legacy.name,
                from.display()
            ));
        }
    }
    Ok(())
}

/// The git admin directory of a linked worktree, from its `.git` file.
fn admin_dir(worktree: &Path) -> Result<PathBuf> {
    let dot_git = worktree.join(".git");
    let text = fs::read_to_string(&dot_git)
        .with_context(|| format!("cannot read {}", dot_git.display()))?;
    let Some(gitdir) = text.trim().strip_prefix("gitdir:") else {
        bail!("{} is not a gitdir file", dot_git.display());
    };
    let path = Path::new(gitdir.trim());
    Ok(if path.is_absolute() {
        path.to_path_buf()
    } else {
        crate::config::normalize(&worktree.join(path))
    })
}

/// The linked worktrees a clone registers whose directories still exist.
fn linked_worktrees(clone: &Path) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let Ok(entries) = fs::read_dir(clone.join(".git/worktrees")) else {
        return paths;
    };
    for entry in entries.flatten() {
        let admin = entry.path();
        let Ok(text) = fs::read_to_string(admin.join("gitdir")) else {
            continue;
        };
        let dot_git = Path::new(text.trim());
        let dot_git = if dot_git.is_absolute() {
            dot_git.to_path_buf()
        } else {
            crate::config::normalize(&admin.join(dot_git))
        };
        if let Some(path) = dot_git.parent() {
            if path.is_dir() {
                paths.push(path.to_path_buf());
            }
        }
    }
    paths.sort();
    paths
}

/// Refuse a move across filesystems: renames there fail halfway.
#[cfg(unix)]
fn same_device(from: &Path, to: &Path) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    let existing = to
        .ancestors()
        .find(|path| path.exists())
        .unwrap_or(Path::new("/"));
    let a = fs::metadata(from).with_context(|| format!("cannot read {}", from.display()))?;
    let b =
        fs::metadata(existing).with_context(|| format!("cannot read {}", existing.display()))?;
    if a.dev() != b.dev() {
        bail!(
            "{} and {} are on different filesystems, so the move cannot be a rename\nhint: set [stack].threads_dir to a directory on the same filesystem as the stack",
            from.display(),
            to.display()
        );
    }
    Ok(())
}

#[cfg(not(unix))]
fn same_device(_from: &Path, _to: &Path) -> Result<()> {
    Ok(())
}

fn run(cmd: &Cmd, label: String, progress: &Progress, runner: &dyn Runner) -> Result<()> {
    let output = progress.run(runner, cmd, label)?;
    if !output.success() {
        bail!(
            "`{}` exited {}\n{}\nhint: fix the cause, then run `pot migrate` again; finished moves are not repeated",
            cmd.display(),
            output.status,
            output.stderr_tail(20)
        );
    }
    Ok(())
}

/// Remove a directory tree that holds only empty directories; anything else
/// stays where it is.
fn remove_if_empty(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            remove_if_empty(&entry.path());
        }
    }
    let _ = fs::remove_dir(dir);
}

fn names(legacy: &[Legacy]) -> String {
    legacy
        .iter()
        .map(|thread| format!("{} ({})", thread.name, thread.root.display()))
        .collect::<Vec<_>>()
        .join(", ")
}

fn disp(path: &Path) -> String {
    path.display().to_string()
}

fn shell(argv: &[&str]) -> String {
    exec::shell_join(&argv.iter().map(|arg| arg.to_string()).collect::<Vec<_>>())
}
