//! `pot down`: stop the stack, keeping the thread's worktrees.

use anyhow::Result;

use crate::argv;
use crate::config::{is_plain_name, ConfigError, Manifest};
use crate::devenv;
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
    let project_dir = root.project_dir();
    // No fetch: the devenv that started the stack is usually still here, and
    // without one the error names how to get it.
    let devenv = match devenv::locate_for_running_stack(runner) {
        devenv::Found::Ready(devenv) => devenv.program,
        devenv::Found::Missing { .. } => {
            anyhow::bail!(
                "`devenv` is not executable\nhint: {}",
                devenv::missing_hint()
            )
        }
    };
    exec::require(&devenv, &devenv::missing_hint())?;
    let cmd =
        Cmd::new(argv::down_argv(&devenv, &resolved.devenv_dir)).with_cwd(project_dir.clone());

    if !project_dir.join("profile").is_file() {
        anyhow::bail!(
            "thread '{}' has no devenv project at {}; start it with `pot up {profile} --thread {}`",
            root.name,
            project_dir.display(),
            root.name
        );
    }
    progress.info(format!(
        "stopping thread {} in {} (worktrees stay)",
        root.name,
        project_dir.display()
    ));
    let output = progress.run(runner, &cmd, "devenv down")?;
    if !output.success() {
        let tail = exec::stderr_tail(&output);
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
    progress.info(format!("thread {}: stopped; worktrees remain", root.name));
    Ok(())
}
