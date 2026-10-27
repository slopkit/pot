//! `pot ls`: the manifest's profiles and the threads on disk.
//!
//! Pure filesystem and manifest reads: no subprocess, no state file.

use std::fs;
use std::io::{self, Write};

use anyhow::Result;

use crate::config::Manifest;
use crate::thread;

/// `profiles:`, one `name  repo, repo` line each, then `threads:`, one
/// `name  count` line each. Both sections are sorted by name.
pub fn ls(m: &Manifest) -> Result<()> {
    let mut out = io::stdout().lock();

    writeln!(out, "profiles:")?;
    for (name, profile) in &m.profiles {
        writeln!(out, "  {name}  {}", profile.repos.join(", "))?;
    }

    writeln!(out, "threads:")?;
    for name in thread::names(m, None)? {
        writeln!(out, "  {name}  {}", repo_count(m, &name))?;
    }

    out.flush()?;
    Ok(())
}

/// The directories inside `threads/<thread>`: one per materialized repo.
fn repo_count(m: &Manifest, thread: &str) -> usize {
    let Ok(entries) = fs::read_dir(m.root.join("threads").join(thread)) else {
        return 0;
    };
    entries
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_type()
                .map(|file_type| file_type.is_dir())
                .unwrap_or(false)
        })
        .count()
}
