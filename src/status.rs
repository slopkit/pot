//! `pot status`: print a thread's rows, derived from the directories on disk
//! and git's worktree list and status.

use std::io::{self, Write};

use anyhow::Result;

use crate::config::Manifest;
use crate::exec::Runner;
use crate::layout::Layout;
use crate::progress::Progress;
use crate::thread::{self, Row};

/// Print one table of every selected thread's rows, or one JSON array.
///
/// With no argument: the thread of the checkout pot runs in, or every thread
/// from a primary checkout that holds none. `all` reports every thread.
pub fn status(
    m: &Manifest,
    layout: &Layout,
    thread: Option<&str>,
    all: bool,
    json: bool,
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<()> {
    let roots = thread::select(layout, thread, all)?;

    let mut rows = Vec::new();
    for root in roots {
        progress.info(format!("thread {}: reading worktree state", root.name));
        let thread_m = if root.path == m.root {
            m.clone()
        } else {
            match thread::manifest(layout, root) {
                Ok(thread_m) => thread_m,
                Err(err) => {
                    progress.warn(format!(
                        "thread {}: cannot read its pot.toml ({err:#}); skipped",
                        root.name
                    ));
                    continue;
                }
            }
        };
        rows.extend(thread::rows(&thread_m, root, progress, runner)?);
    }

    let mut out = io::stdout().lock();
    if json {
        writeln!(out, "{}", serde_json::to_string(&rows)?)?;
        out.flush()?;
        return Ok(());
    }

    write_table(&mut out, &rows)?;
    out.flush()?;
    Ok(())
}

/// `THREAD  REPO  BRANCH  STATE  AHEAD  PATH`, padded and aligned.
fn write_table(out: &mut impl Write, rows: &[Row]) -> io::Result<()> {
    let header: [String; 6] =
        ["THREAD", "REPO", "BRANCH", "STATE", "AHEAD", "PATH"].map(str::to_string);
    let cells: Vec<[String; 6]> = rows
        .iter()
        .map(|row| {
            [
                row.thread.clone(),
                row.repo.clone(),
                row.branch.clone(),
                if row.dirty { "dirty" } else { "clean" }.to_string(),
                if row.ahead > 0 {
                    format!("↑{}", row.ahead)
                } else {
                    "-".to_string()
                },
                row.path.clone(),
            ]
        })
        .collect();

    let mut widths = [0usize; 6];
    for (index, cell) in header.iter().enumerate() {
        widths[index] = width(cell);
    }
    for row in &cells {
        for (index, cell) in row.iter().enumerate() {
            widths[index] = widths[index].max(width(cell));
        }
    }

    write_row(out, &header, &widths)?;
    for row in &cells {
        write_row(out, row, &widths)?;
    }
    Ok(())
}

fn write_row(out: &mut impl Write, cells: &[String; 6], widths: &[usize; 6]) -> io::Result<()> {
    let mut line = String::new();
    for (index, cell) in cells.iter().enumerate() {
        line.push_str(cell);
        if index + 1 < cells.len() {
            line.push_str(&" ".repeat(widths[index] - width(cell)));
            line.push_str("  ");
        }
    }
    writeln!(out, "{}", line.trim_end())
}

fn width(text: &str) -> usize {
    text.chars().count()
}
