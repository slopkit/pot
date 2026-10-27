//! `pot status`: derive each thread's state from the directories on disk and
//! `wt list --format=json`.
//!
//! There is no state file: a thread is the directories under `threads/`, and
//! each repo's branch, dirtiness and divergence come from worktrunk.

use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::argv;
use crate::config::{ConfigError, Manifest};
use crate::exec::{self, Cmd, Runner};

/// One repo's state inside a thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Row {
    pub repo: String,
    pub branch: String,
    pub path: String,
    pub modified: bool,
    pub untracked: bool,
    pub ahead: i64,
    pub behind: i64,
    pub dirty: bool,
}

/// Print one table per thread, or one JSON array of every row.
pub fn status(m: &Manifest, thread: Option<&str>, json: bool, runner: &dyn Runner) -> Result<()> {
    let names = thread_names(m, thread)?;
    let multiple = names.len() > 1;
    let mut report = Vec::with_capacity(names.len());
    for name in names {
        report.push((name.clone(), rows(m, &name, runner)?));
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

/// The requested thread, or every directory under `threads/`, sorted.
fn thread_names(m: &Manifest, thread: Option<&str>) -> Result<Vec<String>> {
    match thread {
        Some(name) => {
            let dir = m.root.join("threads").join(name);
            if !dir.is_dir() {
                return Err(ConfigError::UnknownThread {
                    name: name.to_string(),
                }
                .into());
            }
            Ok(vec![name.to_string()])
        }
        None => {
            let mut names = Vec::new();
            let dir = m.root.join("threads");
            if dir.is_dir() {
                for entry in fs::read_dir(&dir)? {
                    let entry = entry?;
                    if entry.file_type()?.is_dir() {
                        names.push(entry.file_name().to_string_lossy().into_owned());
                    }
                }
            }
            names.sort();
            Ok(names)
        }
    }
}

/// One row per manifest repo that has a directory in the thread.
fn rows(m: &Manifest, thread: &str, runner: &dyn Runner) -> Result<Vec<Row>> {
    let wt = exec::wt_bin();
    let config = m.root.join(".pot/worktrunk.toml");
    let thread_dir = m.root.join("threads").join(thread);
    let mut rows = Vec::new();

    for (repo, entry) in &m.repos {
        let path = thread_dir.join(repo);
        if !path.is_dir() {
            continue;
        }

        let cmd = Cmd::new(argv::list_argv(&wt, &entry.clone, false))
            .with_env("WORKTRUNK_CONFIG_PATH", config.display().to_string());
        let output = runner.run(&cmd)?;
        if !output.success() {
            bail!(
                "`{}` for repo '{repo}' in thread '{thread}' exited {}\n{}",
                cmd.display(),
                output.status,
                output.stderr_tail(20)
            );
        }

        let list: List = serde_json::from_str(&output.stdout).with_context(|| {
            format!("cannot parse `wt list` output for repo '{repo}' in thread '{thread}'")
        })?;

        let Some(item) = list
            .items
            .into_iter()
            .find(|item| item.worktree_path() == Some(path.clone()))
        else {
            continue;
        };

        let changes = item.changes();
        let dirty = changes.staged
            || changes.modified
            || changes.untracked
            || changes.renamed
            || changes.deleted
            || changes.conflicted.unwrap_or(false);
        let branch = item.branch.clone().unwrap_or_else(|| "-".to_string());
        let (ahead, behind) = (item.ahead(), item.behind());
        rows.push(Row {
            repo: repo.clone(),
            branch,
            path: path.display().to_string(),
            modified: changes.modified,
            untracked: changes.untracked,
            ahead,
            behind,
            dirty,
        });
    }

    Ok(rows)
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

#[derive(Debug, Deserialize)]
struct List {
    items: Vec<Item>,
}

#[derive(Debug, Deserialize)]
struct Item {
    branch: Option<String>,
    worktree: Option<Worktree>,
    default_branch: Option<DefaultBranch>,
}

#[derive(Debug, Deserialize)]
struct Worktree {
    path: String,
    changes: Option<Changes>,
}

#[derive(Debug, Default, Deserialize, Clone)]
struct Changes {
    #[serde(default)]
    staged: bool,
    #[serde(default)]
    modified: bool,
    #[serde(default)]
    untracked: bool,
    #[serde(default)]
    renamed: bool,
    #[serde(default)]
    deleted: bool,
    #[serde(default)]
    conflicted: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct DefaultBranch {
    ahead: Option<i64>,
    behind: Option<i64>,
}

impl Item {
    fn worktree_path(&self) -> Option<PathBuf> {
        self.worktree
            .as_ref()
            .map(|worktree| PathBuf::from(&worktree.path))
    }

    fn changes(&self) -> Changes {
        self.worktree
            .as_ref()
            .and_then(|worktree| worktree.changes.as_ref())
            .cloned()
            .unwrap_or_default()
    }

    fn ahead(&self) -> i64 {
        self.default_branch
            .as_ref()
            .and_then(|branch| branch.ahead)
            .unwrap_or(0)
    }

    fn behind(&self) -> i64 {
        self.default_branch
            .as_ref()
            .and_then(|branch| branch.behind)
            .unwrap_or(0)
    }
}
