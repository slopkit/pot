//! A thread's state, derived from its checkout and git.
//!
//! There is no worktree state file: a thread is one checkout of the stack
//! (see [`crate::layout`]), and each repo's branch, dirtiness and divergence
//! come from the canonical clone's worktree list and the worktree itself. The
//! profile marker under `.pot` only records which profile `pot up` started.
//! `status` prints these rows; `clean` decides from them.

use anyhow::{bail, Context, Result};
use serde::Serialize;

use crate::clone;
use crate::config::Manifest;
use crate::devenv;
use crate::exec::{self, Cmd, Runner};
use crate::git;
use crate::layout::{Layout, Root};
use crate::progress::Progress;

/// One repo's state inside a thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Row {
    pub thread: String,
    pub repo: String,
    pub branch: String,
    pub path: String,
    pub modified: bool,
    pub untracked: bool,
    pub ahead: i64,
    pub behind: i64,
    pub dirty: bool,
    /// The worktree's HEAD commit; `None` before the first commit.
    #[serde(skip)]
    pub head: Option<String>,
}

/// The manifest a thread root carries, with the canonical clones pointed at
/// the primary checkout. Each thread reads its own `pot.toml` and profiles,
/// because they live on the thread's branch.
pub fn manifest(layout: &Layout, root: &Root) -> Result<Manifest> {
    Ok(Manifest::load(&root.path)?.with_primary(&layout.primary))
}

/// The threads a command acts on when it takes an optional name: the named
/// one, else the thread of the current checkout, else (from a primary
/// checkout without a thread) every thread.
pub fn select<'a>(layout: &'a Layout, name: Option<&str>, all: bool) -> Result<Vec<&'a Root>> {
    if all {
        return Ok(layout.threads());
    }
    match name {
        Some(name) => Ok(vec![layout.thread(name)?]),
        None => {
            let current = layout.current();
            if current.has_thread() {
                Ok(vec![current])
            } else {
                Ok(layout.threads())
            }
        }
    }
}

/// One row per manifest repo that has a directory in the thread.
///
/// In the primary checkout the directory is the canonical clone itself, which
/// git lists as the main worktree.
///
/// A directory that the repo's canonical clone does not list as a worktree
/// gets no row; `clean` reports it as a stray. Ahead and behind are measured
/// against the repo's ref in the canonical clone (see the glossary).
pub fn rows(
    m: &Manifest,
    root: &Root,
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<Vec<Row>> {
    let git_bin = exec::git_bin();
    let thread = root.name.as_str();
    let mut rows = Vec::new();

    for (repo, entry) in &m.repos {
        let path = root.path.join(&entry.clone_rel);
        if !path.is_dir() {
            continue;
        }
        let path = std::fs::canonicalize(&path).unwrap_or(path);

        if !clone::is_git_checkout(&entry.clone) {
            bail!(
                "repo '{repo}' has no canonical clone at {}\nhint: run `pot clone <profile>` (or `pot up <profile>`) to create it",
                entry.clone.display()
            );
        }

        let context = || format!("repo '{repo}' in thread '{thread}'");
        let list = Cmd::new(git::worktree_list_argv(&git_bin, &entry.clone));
        let output = progress.run(
            runner,
            &list,
            format!("repo {repo}: reading worktree state"),
        )?;
        if !output.success() {
            bail!(
                "`{}` for {} exited {}\n{}",
                list.display(),
                context(),
                output.status,
                output.stderr_tail(20)
            );
        }
        let worktrees = git::parse_worktree_list(&output.stdout);
        let Some(worktree) = git::worktree_at(&worktrees, &path) else {
            continue;
        };

        let changes = git::changes(runner, &git_bin, &path).with_context(context)?;
        let (ahead, behind) = match worktree.head.as_deref() {
            Some(head) => {
                let base = git::resolve_base(runner, &git_bin, &entry.clone, &entry.base_ref)
                    .with_context(context)?;
                (
                    git::ahead(runner, &git_bin, &entry.clone, &base, head)
                        .with_context(context)?,
                    git::behind(runner, &git_bin, &entry.clone, &base, head)
                        .with_context(context)?,
                )
            }
            None => (0, 0),
        };
        rows.push(Row {
            thread: thread.to_string(),
            repo: repo.clone(),
            branch: worktree.branch.clone().unwrap_or_else(|| "-".to_string()),
            path: path.display().to_string(),
            modified: changes.modified,
            untracked: changes.untracked,
            ahead,
            behind,
            dirty: changes.dirty(),
            head: worktree.head.clone(),
        });
    }

    Ok(rows)
}

/// What `devenv processes list` says when no process manager runs for the
/// project: after a stop, after a crash, and where none ever ran. The words are
/// the same in devenv 2.4 and 2.5.
const NOTHING_RUNS: &str = "No process manager is running";

/// What it says to process-compose's stack, which `devenv down` can stop.
const NOT_NATIVE: &str = "only supported with the native process manager";

/// Whether devenv got as far as starting something in `dot_devenv`, the
/// thread's `.devenv`. Its shell links `run` and makes `state` before the first
/// process, and a stop keeps both. An `up` that fails earlier, for example
/// because the inputs cannot be locked, leaves a `.devenv` without them.
///
/// The files do not say that a stack has stopped: devenv writes its PID file
/// only once every process is ready, so without one a process may still run.
///
/// With a `profile:` in `devenv.yaml` all of this is one level down, in
/// `.devenv/profiles/<names>`.
fn may_have_started(dot_devenv: &std::path::Path) -> bool {
    // `run` may point to a directory that is gone.
    let started = |dir: &std::path::Path| {
        ["run", "state"]
            .iter()
            .any(|name| dir.join(name).symlink_metadata().is_ok())
    };
    started(dot_devenv)
        || match std::fs::read_dir(dot_devenv.join("profiles")) {
            // An entry that cannot be read says nothing, so it counts as started.
            Ok(mut entries) => entries.any(|e| e.map_or(true, |e| started(&e.path()))),
            Err(err) => err.kind() != std::io::ErrorKind::NotFound,
        }
}

/// Refuse to work on a thread whose devenv process manager is still running.
/// `devenv processes list` exits 0 while a manager answers. It exits 1 when
/// none runs, and also when it cannot tell: its launcher does not start,
/// `devenv.yaml` does not parse, or the manager is process-compose, which it
/// cannot list. So only [`NOTHING_RUNS`] passes.
///
/// The check is read-only and shared by `clean`, `pull` and `migrate`, so they
/// cannot drift on the skip rules: no profile marker and a marker naming a
/// profile the manifest no longer declares pass. Without an answer from devenv,
/// a thread passes only when no stack ever started in it ([`may_have_started`]).
/// A stack can outlive the devenv that started it, as after an update from a
/// pot that carried its own.
/// `action` names the command in the hint: "before cleaning", "before pulling".
pub fn ensure_not_running(
    m: &Manifest,
    thread: &str,
    project_dir: &std::path::Path,
    action: &str,
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<()> {
    let Ok(profile) = std::fs::read_to_string(project_dir.join("profile")) else {
        return Ok(());
    };
    let profile = profile.trim();
    let Ok(resolved) = m.profile(profile) else {
        return Ok(());
    };
    let cannot_tell = |why: &str, help: String| -> Result<()> {
        if !may_have_started(&project_dir.join(".devenv")) {
            return Ok(());
        }
        bail!(
            "not {action}: cannot tell whether thread '{thread}' is still running ({why})\n{help}"
        )
    };
    let get_one = || format!("hint: {}", devenv::missing_hint());
    // Never a fetch: these commands do not start anything.
    let devenv = match devenv::locate_for_running_stack(runner) {
        devenv::Found::Ready(devenv) if exec::program_exists(&devenv.program) => devenv.program,
        devenv::Found::Ready(devenv) => {
            return cannot_tell(
                &format!("`{}` is not executable", devenv.program),
                get_one(),
            )
        }
        devenv::Found::Missing { .. } => {
            return cannot_tell("this host has no devenv to ask", get_one())
        }
    };

    progress.info(format!(
        "thread {thread}: checking whether the stack is running"
    ));
    let cmd = Cmd::new(vec![
        devenv,
        "--from".to_string(),
        format!("path:{}", resolved.devenv_dir.display()),
        "processes".to_string(),
        "list".to_string(),
    ])
    .with_cwd(project_dir.to_path_buf());
    let output = match runner.run(&cmd) {
        Ok(output) => output,
        Err(err) => {
            // The error's other lines are a hint for a tool pot did not fetch.
            let err = format!("{err:#}");
            return cannot_tell(err.lines().next().unwrap_or_default(), get_one());
        }
    };
    if output.success() {
        bail!(
            "thread '{thread}' is still running; stop it with `pot down {profile} --thread {thread}` \
             before {action}"
        );
    }
    if output.stderr.contains(NOTHING_RUNS) {
        return Ok(());
    }
    // Any other failure would stop `pot down` too.
    let down = format!("`pot down {profile} --thread {thread}` stops the stack if it runs");
    let hint = if output.stderr.contains(NOT_NATIVE) {
        format!("{down}; then try again")
    } else {
        format!("fix what devenv reports, or set POT_DEVENV to a devenv that works; then {down}")
    };
    cannot_tell(
        &format!("`{}` exited {}", cmd.display(), output.status),
        format!("stderr:\n{}\nhint: {hint}", exec::stderr_tail(&output)),
    )
}
