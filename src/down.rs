//! `pot down`: stop the stack, keeping the thread's worktrees.

use anyhow::Result;

use crate::argv;
use crate::config::Manifest;
use crate::exec::{self, Cmd, Runner};
use crate::plan;
use crate::progress::Progress;

/// Run `devenv down` in the profile directory.
pub fn down(
    m: &Manifest,
    profile: &str,
    thread: Option<&str>,
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<()> {
    let plan = plan::thread_plan(m, profile, thread, None, None)?;
    let devenv = exec::devenv_bin();
    let cmd = Cmd::new(argv::down_argv(&devenv)).with_cwd(plan.devenv_dir.clone());

    exec::require_devenv()?;
    progress.info(format!(
        "stopping the stack in {} (worktrees stay)",
        plan.devenv_dir.display()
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
