//! `pot ci`: verify the stack against canonical refs.
//!
//! Verification mode is the profile's own `devenv test`: no `-o` overrides,
//! so the canonical inputs in `devenv.yaml` are what runs.

use anyhow::Result;

use crate::argv;
use crate::config::Manifest;
use crate::exec::{self, Cmd, Exec};

/// Run `devenv test` in the profile directory. The child owns the terminal,
/// and its exit code is pot's.
pub fn ci(m: &Manifest, profile: &str, exe: &dyn Exec) -> Result<()> {
    let resolved = m.profile(profile)?;
    let devenv = exec::devenv_bin();
    let cmd = Cmd::new(argv::test_argv(&devenv)).with_cwd(resolved.devenv_dir);
    exe.exec(&cmd)
}
