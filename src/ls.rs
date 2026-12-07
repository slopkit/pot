//! `pot ls`: the manifest's profiles and the stack's threads.
//!
//! Pure filesystem and manifest reads: no subprocess, no state file.

use std::io::{self, Write};

use anyhow::Result;

use crate::config::Manifest;
use crate::layout::Layout;

/// `profiles:`, one `name  repo, repo` line each, then `threads:`, one
/// `name  repos  path` line each, the primary checkout's thread first. The
/// repo count is the manifest repos with a directory in the thread's checkout.
pub fn ls(m: &Manifest, layout: &Layout) -> Result<()> {
    let mut out = io::stdout().lock();

    writeln!(out, "profiles:")?;
    for (name, profile) in &m.profiles {
        writeln!(out, "  {name}  {}", profile.repos.join(", "))?;
    }

    writeln!(out, "threads:")?;
    for root in layout.threads() {
        let count = m
            .repos
            .values()
            .filter(|repo| root.path.join(&repo.clone_rel).is_dir())
            .count();
        let mark = if root.primary { " (primary)" } else { "" };
        writeln!(
            out,
            "  {}  {count}  {}{mark}",
            root.name,
            root.path.display()
        )?;
    }

    out.flush()?;
    Ok(())
}
