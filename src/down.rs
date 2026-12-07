//! `pot down`: stop the stack, keeping the thread's worktrees.

use anyhow::Result;

use crate::argv;
use crate::config::{is_plain_name, ConfigError, Manifest};
use crate::exec::{self, Cmd, Runner};
use crate::layout::Layout;
use crate::progress::Progress;
use crate::thread;

/// Run `devenv down` in the thread's project directory: the named thread, else
/// the thread of the checkout pot runs in.
pub fn down(
    m: &Manifest,
    layout: &Layout,
    profile: &str,
    thread: Option<&str>,
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<()> {
    let root = match thread {
        Some(name) => {
            if !is_plain_name(name) {
                return Err(ConfigError::InvalidThread {
                    name: name.to_string(),
                }
                .into());
            }
            layout.thread(name)?.clone()
        }
        None => layout.current().clone(),
    };
    let thread_m = if root.path == m.root {
        m.clone()
    } else {
        thread::manifest(layout, &root)?
    };
    let resolved = thread_m.profile(profile)?;
    let plan = Plan {
        thread: root.name.clone(),
        project_dir: root.project_dir(),
    };
    let devenv = exec::devenv_bin();
    let cmd =
        Cmd::new(argv::down_argv(&devenv, &resolved.devenv_dir)).with_cwd(plan.project_dir.clone());

    exec::require_devenv()?;
    if !plan.project_dir.join("profile").is_file() {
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

struct Plan {
    thread: String,
    project_dir: std::path::PathBuf,
}
