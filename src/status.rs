//! `pot status`: print a thread's rows, derived from the directories on disk
//! and git's worktree list and status.

use std::io::{self, Write};

use anyhow::{bail, Result};
use serde_json::Value;

use crate::config::Manifest;
use crate::exec::Runner;
use crate::layout::Layout;
use crate::pile;
use crate::progress::Progress;
use crate::thread::{self, Row};

/// Print one table of every selected thread's rows, or one JSON array.
///
/// With no argument: the thread of the checkout pot runs in, or every thread
/// from a primary checkout that holds none. `all` reports every thread.
/// `landing` adds what Pile says about each thread's Pile Thread; nothing else
/// here needs the network.
#[allow(clippy::too_many_arguments)]
pub fn status(
    m: &Manifest,
    layout: &Layout,
    thread: Option<&str>,
    all: bool,
    landing: bool,
    json: bool,
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<()> {
    let roots = thread::select(layout, thread, all)?;

    let mut rows: Vec<Row> = Vec::new();
    // One for each row: what Pile says about its repo.
    let mut on_pile: Vec<Option<Value>> = Vec::new();
    let mut texts = String::new();
    let mut unanswered = Vec::new();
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
        let own = thread::rows(&thread_m, root, progress, runner)?;
        if landing {
            let said = match pile::landing(&own, progress, runner) {
                Ok(said) => said,
                // The rows are still true without an answer, and so is the
                // answer for other threads.
                Err(err) => {
                    progress.warn(format!("thread {}: {err:#}", root.name));
                    unanswered.push(root.name.clone());
                    None
                }
            };
            match said {
                Some(said) => {
                    texts.push_str(&format!("\n{}: {}", root.name, said.text));
                    on_pile.extend(said.rows);
                }
                None => on_pile.resize(on_pile.len() + own.len(), None),
            }
        }
        rows.extend(own);
    }

    let mut out = io::stdout().lock();
    if json {
        let mut array = serde_json::to_value(&rows)?;
        // Without the option the rows are what they always were.
        for (row, said) in array.as_array_mut().into_iter().flatten().zip(on_pile) {
            row["pile"] = said.unwrap_or(Value::Null);
        }
        writeln!(out, "{array}")?;
    } else {
        write_table(&mut out, &rows)?;
        write!(out, "{texts}")?;
        if landing && texts.is_empty() && unanswered.is_empty() {
            progress.info("no thread here is on the branch of a Pile Thread");
        }
    }
    out.flush()?;
    if !unanswered.is_empty() {
        bail!("Pile gave no answer for: {}", unanswered.join(", "));
    }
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
