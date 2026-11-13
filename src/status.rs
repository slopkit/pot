//! `pot status`: print a thread's rows, derived from the directories on disk
//! and `wt list --format=json`.

use std::io::{self, Write};

use anyhow::Result;

use crate::config::Manifest;
use crate::exec::Runner;
use crate::progress::Progress;
use crate::thread::{self, Row};

/// Print one table per thread, or one JSON array of every row.
pub fn status(
    m: &Manifest,
    thread: Option<&str>,
    json: bool,
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<()> {
    let names = thread::names(m, thread)?;
    let multiple = names.len() > 1;
    let mut report = Vec::with_capacity(names.len());
    for name in names {
        progress.info(format!("thread {name}: reading worktree state"));
        report.push((name.clone(), thread::rows(m, &name, progress, runner)?));
    }

    let mut out = io::stdout().lock();
    if json {
        let flat: Vec<&Row> = report.iter().flat_map(|(_, rows)| rows).collect();
        writeln!(out, "{}", serde_json::to_string(&flat)?)?;
        out.flush()?;
        return Ok(());
    }

    for (name, rows) in &report {
        if multiple {
            writeln!(out, "thread: {name}")?;
        }
        write_table(&mut out, rows)?;
    }
    out.flush()?;
    Ok(())
}

/// `REPO  BRANCH  STATE  AHEAD  PATH`, padded and aligned.
fn write_table(out: &mut impl Write, rows: &[Row]) -> io::Result<()> {
    let header: [String; 5] = ["REPO", "BRANCH", "STATE", "AHEAD", "PATH"].map(str::to_string);
    let cells: Vec<[String; 5]> = rows
        .iter()
        .map(|row| {
            [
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

    let mut widths = [0usize; 5];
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

fn write_row(out: &mut impl Write, cells: &[String; 5], widths: &[usize; 5]) -> io::Result<()> {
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
