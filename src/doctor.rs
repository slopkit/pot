//! `pot doctor`: say whether this host and this stack can run `pot up`.
//!
//! The checks are deliberately read-only. pot never installs Nix, edits
//! `~/.config/nix`, or repairs a store; it names the missing layer and the
//! command that fixes it.

use std::collections::BTreeMap;

use anyhow::Result;
use serde::Serialize;

use crate::clone::is_git_checkout;
use crate::config::Manifest;
use crate::devenv;
use crate::exec::{self, Cmd, Runner};
use crate::layout::Layout;
use crate::pile;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Ok,
    Warn,
    Fail,
}

#[derive(Debug, Serialize)]
struct Check {
    name: String,
    status: Status,
    detail: String,
}

impl Check {
    fn ok(name: impl Into<String>, detail: impl Into<String>) -> Check {
        Check {
            name: name.into(),
            status: Status::Ok,
            detail: detail.into(),
        }
    }

    fn fail(name: impl Into<String>, detail: impl Into<String>) -> Check {
        Check {
            name: name.into(),
            status: Status::Fail,
            detail: detail.into(),
        }
    }
}

/// Run every check, print the report, and return an error when something
/// required is missing.
pub fn doctor(m: &Manifest, layout: &Layout, json: bool, runner: &dyn Runner) -> Result<()> {
    let mut checks = Vec::new();

    checks.push(Check::ok(
        "pot",
        format!("{} at {}", env!("CARGO_PKG_VERSION"), m.root.display()),
    ));
    checks.push(Check::ok(
        "manifest",
        format!(
            "{} profile(s), {} repo(s) in {}",
            m.profiles.len(),
            m.repos.len(),
            m.root.join("pot.toml").display()
        ),
    ));

    let mut git = probe(
        "git",
        &exec::git_bin(),
        "install git (needed for worktrees, clone, fetch, and rebase) or set POT_GIT",
        runner,
    );
    if git.status == Status::Ok {
        if let Some(found) = exec::version(&git.detail) {
            if found < crate::git::MIN_GIT {
                git.status = Status::Fail;
                git.detail = format!("{}; {}", git.detail, crate::git::min_git_hint());
            }
        }
    }
    checks.push(git);
    checks.push(devenv_check(runner));

    for (name, profile) in &m.profiles {
        let unknown: Vec<&str> = profile
            .repos
            .iter()
            .filter(|repo| !m.repos.contains_key(repo.as_str()))
            .map(String::as_str)
            .collect();
        if !unknown.is_empty() {
            checks.push(Check::fail(
                format!("profile {name}"),
                format!(
                    "profile references unknown repo(s) {}; declare them under [repos.<name>] in pot.toml",
                    unknown.join(", ")
                ),
            ));
            continue;
        }

        let mut detail = profile.devenv_dir.display().to_string();
        if !profile.devenv_dir.is_dir() {
            checks.push(Check::fail(
                format!("profile {name}"),
                format!("{detail} is missing; create the devenv project for profile '{name}'"),
            ));
            continue;
        }
        let has_yaml = profile.devenv_dir.join("devenv.yaml").is_file();
        let has_nix = profile.devenv_dir.join("devenv.nix").is_file();
        match (has_yaml, has_nix) {
            (true, true) => {}
            (false, true) => {
                detail.push_str(" (no devenv.yaml; devenv will use its defaults)");
            }
            (true, false) => {
                detail.push_str(" (no devenv.nix; the profile defines no packages or processes)");
            }
            (false, false) => {
                detail.push_str(" (no devenv.yaml or devenv.nix)");
            }
        }
        let status = if has_yaml && has_nix {
            Status::Ok
        } else {
            Status::Warn
        };
        checks.push(Check {
            name: format!("profile {name}"),
            status,
            detail,
        });
    }

    let mut profiles_for: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (profile, entry) in &m.profiles {
        for repo in &entry.repos {
            profiles_for.entry(repo).or_default().push(profile);
        }
    }
    for (repo, entry) in &m.repos {
        if is_git_checkout(&entry.clone) {
            let git_bin = exec::git_bin();
            checks.push(
                match pile::moved_origin(runner, &git_bin, &entry.clone, &entry.url) {
                    Ok(Some(origin)) => Check {
                        name: format!("repo {repo}"),
                        status: Status::Warn,
                        detail: format!(
                            "{} still uses {}, but pot.toml names {}; when the repo moved, run `{}`",
                            entry.clone.display(),
                            pile::without_login(&origin),
                            pile::without_login(&entry.url),
                            pile::set_origin_hint(&git_bin, &entry.clone, &entry.url)
                        ),
                    },
                    // A missing git has its own check above.
                    _ => Check::ok(format!("repo {repo}"), entry.clone.display().to_string()),
                },
            );
        } else {
            let profile = profiles_for
                .get(repo.as_str())
                .and_then(|profiles| profiles.first())
                .copied()
                .unwrap_or("<profile>");
            checks.push(Check::fail(
                format!("repo {repo}"),
                format!(
                    "{} is not a git checkout; run `pot clone {profile}` (or `pot up {profile}`)",
                    entry.clone.display()
                ),
            ));
        }
    }

    checks.push(if layout.stack_repo {
        Check::ok(
            "stack repo",
            format!(
                "primary checkout {}, {} thread root(s)",
                layout.primary.display(),
                layout.roots.len() - 1
            ),
        )
    } else {
        Check {
            name: "stack repo".to_string(),
            status: Status::Warn,
            detail: format!(
                "{} is not a git repo, so it holds one thread at most; commit pot.toml and profiles/ (ignoring repos/ and .pot/) to give threads their own checkouts",
                layout.primary.display()
            ),
        }
    });
    let threads_dir = crate::config::normalize(&m.threads_dir());
    checks.push(if threads_dir.starts_with(&layout.primary) {
        Check::fail(
            "threads_dir",
            format!(
                "{} is inside the primary checkout; set [stack].threads_dir to a directory outside it",
                threads_dir.display()
            ),
        )
    } else {
        Check::ok("threads_dir", threads_dir.display().to_string())
    });
    let legacy = layout.legacy();
    if !legacy.is_empty() {
        checks.push(Check {
            name: "layout".to_string(),
            status: Status::Warn,
            detail: format!(
                "{} thread(s) in the old threads/<thread> layout ({}); run `pot migrate --dry-run`, then `pot migrate`",
                legacy.len(),
                legacy
                    .iter()
                    .map(|thread| thread.dir().display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        });
    }

    let leftover = m.root.join(".pot/worktrunk.toml");
    if leftover.exists() {
        checks.push(Check {
            name: "worktrunk".to_string(),
            status: Status::Warn,
            detail: format!(
                "{} is left over from worktrunk; pot no longer reads it, so delete it",
                leftover.display()
            ),
        });
    }

    let failed = checks.iter().filter(|c| c.status == Status::Fail).count();
    let warned = checks.iter().filter(|c| c.status == Status::Warn).count();

    if json {
        #[derive(Serialize)]
        struct Report<'a> {
            ok: bool,
            failed: usize,
            warned: usize,
            checks: &'a [Check],
        }
        println!(
            "{}",
            serde_json::to_string_pretty(&Report {
                ok: failed == 0,
                failed,
                warned,
                checks: &checks,
            })?
        );
    } else {
        print_report(&checks, failed, warned);
    }

    if failed > 0 {
        anyhow::bail!("doctor found {failed} failed check(s); fix them and run `pot doctor` again");
    }
    Ok(())
}

fn print_report(checks: &[Check], failed: usize, warned: usize) {
    let width = checks
        .iter()
        .map(|check| check.name.chars().count())
        .max()
        .unwrap_or(4);
    for check in checks {
        let mark = match check.status {
            Status::Ok => "ok",
            Status::Warn => "warn",
            Status::Fail => "FAIL",
        };
        println!(
            "{mark:<4}  {name:<width$}  {detail}",
            name = check.name,
            detail = check.detail
        );
    }
    let ok = checks.len() - failed - warned;
    if failed == 0 && warned == 0 {
        println!("\npot doctor: {ok} checks passed");
    } else {
        println!("\npot doctor: {ok} ok, {warned} warning(s), {failed} failed");
    }
}

/// Which devenv `pot up` runs and where it comes from, or how to get one.
///
/// A host without devenv is a warning, not a failure, while pot can fetch one:
/// the first `pot up` does. It fails when pot cannot (`POT_OFFLINE`, or a
/// platform no pot-devenv is built for).
fn devenv_check(runner: &dyn Runner) -> Check {
    let (min_major, min_minor) = devenv::MIN_DEVENV;
    let found = match devenv::locate(runner) {
        devenv::Found::Ready(found) => found,
        devenv::Found::Missing { too_old } => {
            let old = too_old
                .map(|line| format!("`devenv` on PATH is {line}, which pot does not use; "))
                .unwrap_or_default();
            let (status, detail) = if devenv::fetchable() && !devenv::offline() {
                (
                    Status::Warn,
                    format!(
                        "{old}no devenv {min_major}.{min_minor} or newer on this host: the first \
                         `pot up` fetches the one for pot {} (about {} MB); `pot fetch-devenv` \
                         does it now",
                        env!("CARGO_PKG_VERSION"),
                        devenv::DOWNLOAD_MB
                    ),
                )
            } else {
                (
                    Status::Fail,
                    format!(
                        "{old}no devenv {min_major}.{min_minor} or newer on this host; {}",
                        devenv::missing_hint()
                    ),
                )
            };
            return Check {
                name: "devenv".to_string(),
                status,
                detail,
            };
        }
    };
    let mut check = probe("devenv", &found.program, &devenv::missing_hint(), runner);
    if check.status == Status::Ok {
        if exec::version(&check.detail).is_some_and(|version| version < devenv::MIN_DEVENV) {
            check.status = Status::Fail;
            check.detail = format!(
                "{}; pot needs devenv {min_major}.{min_minor} or newer for per-thread projects (`--from`)",
                check.detail
            );
        }
        check.detail = match found.source {
            devenv::Source::Path => format!("{}, on PATH", check.detail),
            source => format!("{}, {} ({})", check.detail, source.label(), found.program),
        };
    }
    check
}

/// Run `<program> --version` and turn the result into one check.
fn probe(label: &str, program: &str, hint: &str, runner: &dyn Runner) -> Check {
    if !exec::program_exists(program) {
        return Check::fail(label, format!("`{program}` not found on PATH; {hint}"));
    }
    let cmd = Cmd::new(vec![program.to_string(), "--version".to_string()]);
    match runner.run(&cmd) {
        Ok(output) if output.success() => {
            let version = exec::first_line(&output.stdout)
                .or_else(|| exec::first_line(&output.stderr))
                .unwrap_or_else(|| "installed (no version output)".to_string());
            Check::ok(label, version)
        }
        Ok(output) => {
            let tail = output.stderr_tail(5);
            Check::fail(
                label,
                format!("`{}` exited {}\n{}", cmd.display(), output.status, tail),
            )
        }
        Err(err) => Check::fail(label, format!("`{}` could not run: {err:#}", cmd.display())),
    }
}
