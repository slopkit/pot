//! `pot down`: stop the stack, keeping the thread's worktrees.

use anyhow::Result;

use crate::argv;
use crate::config::Manifest;
use crate::exec::{self, Cmd, Runner};
use crate::plan;
use crate::progress::Progress;
use crate::thread;

/// Run `devenv down` in the thread's project directory.
pub fn down(
    m: &Manifest,
    profile: &str,
    thread: Option<&str>,
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<()> {
    // Running `pot down` from inside a worktree stops that thread. Otherwise
    // the profile name is the default thread, matching `pot up`.
    let current = thread::current(m);
    let plan = plan::thread_plan(m, profile, thread.or(current.as_deref()), None, None)?;
    let devenv = exec::devenv_bin();
    let cmd =
        Cmd::new(argv::down_argv(&devenv, &plan.devenv_dir)).with_cwd(plan.project_dir.clone());

    exec::require_devenv()?;
    if !plan.project_dir.is_dir() {
        anyhow::bail!(
            "thread '{}' has no devenv project at {}; start it with `pot up {profile} --thread {}`",
            plan.thread,
            plan.project_dir.display(),
            plan.thread
        );
    }
    progress.info(format!(
        "stopping thread {} in {} (worktrees stay)",
        plan.thread,
        plan.project_dir.display()
    ));
    let output = progress.run(runner, &cmd, "devenv down")?;
    if !output.success() {
        let tail = output.stderr_tail(20);
        let tail = if tail.trim().is_empty() {
            "<no stderr>".to_string()
        } else {
            tail
        };
        anyhow::bail!(
            "`{}` exited {}\nstderr:\n{}",
            cmd.display(),
            output.status,
            tail
        );
    }

    if !output.stdout.is_empty() {
        print!("{}", output.stdout);
    }
    if !output.stderr.is_empty() {
        eprint!("{}", output.stderr);
    }
    progress.info(format!("thread {}: stopped; worktrees remain", plan.thread));
    Ok(())
}
