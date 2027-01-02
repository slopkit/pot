//! `pot ci`: verify the stack against canonical refs.
//!
//! Verification mode is the profile's own `devenv test`: no `-o` overrides,
//! so the canonical inputs in `devenv.yaml` are what runs.

use anyhow::Result;

use crate::argv;
use crate::clone;
use crate::config::Manifest;
use crate::devenv;
use crate::exec::{self, Cmd, Exec, Runner};
use crate::progress::Progress;

/// Run `devenv test` in the profile directory. The child owns the terminal,
/// and its exit code is pot's.
pub fn ci(
    m: &Manifest,
    profile: &str,
    progress: &Progress,
    runner: &dyn Runner,
    exe: &dyn Exec,
) -> Result<()> {
    let resolved = m.profile(profile)?;
    clone::ensure_profile(m, profile, progress, runner, false)?;
    let devenv = devenv::ensure(progress, runner)?;

    let cmd = exec::non_interactive(
        Cmd::new(argv::test_argv(&devenv)).with_cwd(resolved.devenv_dir.clone()),
    );
    progress.info(format!(
        "profile {profile}: running devenv test against canonical refs in {}",
        resolved.devenv_dir.display()
    ));
    progress.command(&cmd);
    progress.info("handing the terminal to devenv; its output follows");
    progress.finish();
    exe.exec(&cmd)
}
