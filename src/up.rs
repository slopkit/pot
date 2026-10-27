//! `pot up`: materialize the thread, then hand the terminal to devenv.

use std::io::Write;

use anyhow::Result;
use serde_json::Value;

use crate::argv;
use crate::config::Manifest;
use crate::exec::{self, Cmd, Exec, Output, Runner};
use crate::plan::{self, Worktree};

/// Materialize every worktree of the thread, then exec `devenv … up`.
#[allow(clippy::too_many_arguments)]
pub fn up(
    m: &Manifest,
    profile: &str,
    thread: Option<&str>,
    branch: Option<&str>,
    base: Option<&str>,
    dry_run: bool,
    runner: &dyn Runner,
    exe: &dyn Exec,
) -> Result<()> {
    let plan = plan::thread_plan(m, profile, thread, branch, base)?;
    let wt = exec::wt_bin();
    let devenv = exec::devenv_bin();
    let config = m.root.join(".pot/worktrunk.toml");

    if dry_run {
        for worktree in &plan.worktrees {
            println!(
                "{}",
                exec::shell_join(&argv::list_argv(&wt, &worktree.clone, true))
            );
            println!(
                "{}",
                exec::shell_join(&argv::switch_argv(
                    &wt,
                    &m.root,
                    worktree,
                    &plan.branch,
                    &worktree.base,
                    true
                ))
            );
        }
        println!("{}", exec::shell_join(&argv::up_argv(&devenv, &plan)));
        return Ok(());
    }

    let mut materialized: Vec<&Worktree> = Vec::new();
    for worktree in &plan.worktrees {
        let list = Cmd::new(argv::list_argv(&wt, &worktree.clone, true))
            .with_env("WORKTRUNK_CONFIG_PATH", config.display().to_string());
        let output = runner.run(&list)?;
        if !output.success() {
            return Err(failure(&list, &output, &materialized, None));
        }

        let create = !branch_exists(&output.stdout, &plan.branch);
        let switch = Cmd::new(argv::switch_argv(
            &wt,
            &m.root,
            worktree,
            &plan.branch,
            &worktree.base,
            create,
        ))
        .with_env("WORKTRUNK_CONFIG_PATH", config.display().to_string());
        let output = runner.run(&switch)?;
        if !output.success() {
            let reported = reported_path(&output.stdout);
            return Err(failure(
                &switch,
                &output,
                &materialized,
                reported.map(|path| (worktree, path)),
            ));
        }

        materialized.push(worktree);
        println!("{} -> {}", worktree.repo, worktree.path.display());
    }

    let cmd = Cmd::new(argv::up_argv(&devenv, &plan)).with_cwd(plan.devenv_dir.clone());
    std::io::stdout().flush()?;
    exe.exec(&cmd)
}

/// A subprocess failure: the command, what already exists, and the stderr tail.
fn failure(
    cmd: &Cmd,
    output: &Output,
    materialized: &[&Worktree],
    reported: Option<(&Worktree, String)>,
) -> anyhow::Error {
    let mut report = String::new();
    for worktree in materialized {
        report.push_str(&format!(
            "materialized {} -> {}\n",
            worktree.repo,
            worktree.path.display()
        ));
    }
    if let Some((worktree, path)) = reported {
        report.push_str(&format!("materialized {} -> {path}\n", worktree.repo));
    }
    if report.is_empty() {
        report.push_str("materialized nothing\n");
    }

    let tail = output.stderr_tail(20);
    let tail = if tail.trim().is_empty() {
        "<no stderr>".to_string()
    } else {
        tail
    };

    anyhow::anyhow!(
        "`{}` exited {}\n{}stderr:\n{}",
        cmd.display(),
        output.status,
        report,
        tail
    )
}

/// True when a `wt list --format=json` payload mentions the branch.
fn branch_exists(stdout: &str, branch: &str) -> bool {
    match serde_json::from_str::<Value>(stdout) {
        Ok(value) => has_string(&value, branch),
        Err(_) => false,
    }
}

/// The worktree path worktrunk reports for a switch, even on a nonzero exit.
fn reported_path(stdout: &str) -> Option<String> {
    let value = serde_json::from_str::<Value>(stdout).ok()?;
    find_key(&value, "path").map(str::to_string)
}

fn has_string(value: &Value, needle: &str) -> bool {
    match value {
        Value::String(text) => text == needle,
        Value::Array(items) => items.iter().any(|item| has_string(item, needle)),
        Value::Object(map) => map.values().any(|item| has_string(item, needle)),
        _ => false,
    }
}

fn find_key<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    match value {
        Value::Object(map) => {
            if let Some(Value::String(text)) = map.get(key) {
                return Some(text);
            }
            map.values().find_map(|item| find_key(item, key))
        }
        Value::Array(items) => items.iter().find_map(|item| find_key(item, key)),
        _ => None,
    }
}
