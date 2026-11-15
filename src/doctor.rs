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
use crate::exec::{self, Cmd, Runner};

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

    fn warn(name: impl Into<String>, detail: impl Into<String>) -> Check {
        Check {
            name: name.into(),
            status: Status::Warn,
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
pub fn doctor(m: &Manifest, json: bool, runner: &dyn Runner) -> Result<()> {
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

    checks.push(probe(
        "git",
        &exec::git_bin(),
        "install git (needed to create canonical clones) or set POT_GIT",
        runner,
    ));
    checks.push(probe(
        "wt",
        &exec::wt_bin(),
        "install worktrunk (e.g. `nix profile add nixpkgs#worktrunk`) or set POT_WT",
        runner,
    ));
    let mut devenv = probe(
        "devenv",
        &exec::devenv_bin(),
        "install devenv 2.4 or newer (e.g. `nix profile add nixpkgs#devenv`) or set POT_DEVENV",
        runner,
    );
    if devenv.status == Status::Ok {
        if let Some((major, minor)) = version(&devenv.detail) {
            if (major, minor) < (2, 4) {
                devenv.status = Status::Fail;
                devenv.detail = format!(
                    "{}; pot needs devenv 2.4 or newer for per-thread projects (`--from`)",
                    devenv.detail
                );
            }
        }
    }
    checks.push(devenv);

    // Nix is usually how devenv is installed, but a standalone devenv can work
    // without it on the PATH. Report, do not fail.
    let nix = probe(
        "nix",
        "nix",
        "install Nix with flakes if devenv needs it; see the README setup section",
        runner,
    );
    let nix_ok = nix.status == Status::Ok;
    checks.push(if nix_ok {
        nix
    } else {
        Check::warn("nix", nix.detail)
    });
    if nix_ok {
        checks.push(probe_flakes(runner));
    }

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
            checks.push(Check::ok(
                format!("repo {repo}"),
                entry.clone.display().to_string(),
            ));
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

/// Run `<program> --version` and turn the result into one check.
fn probe(label: &str, program: &str, hint: &str, runner: &dyn Runner) -> Check {
    if !exec::program_exists(program) {
        return Check::fail(label, format!("`{program}` not found on PATH; {hint}"));
    }
    let cmd = Cmd::new(vec![program.to_string(), "--version".to_string()]);
    match runner.run(&cmd) {
        Ok(output) if output.success() => {
            let version = first_line(&output.stdout)
                .or_else(|| first_line(&output.stderr))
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

/// devenv needs `nix-command` and `flakes`; say so before the first evaluation.
fn probe_flakes(runner: &dyn Runner) -> Check {
    let cmd = Cmd::new(vec![
        "nix".to_string(),
        "config".to_string(),
        "show".to_string(),
        "experimental-features".to_string(),
    ]);
    match runner.run(&cmd) {
        Ok(output) if output.success() => {
            let features = output.stdout.trim();
            let has_flakes = features.contains("flakes") && features.contains("nix-command");
            if has_flakes {
                Check::ok("nix flakes", format!("enabled ({features})"))
            } else {
                Check::fail(
                    "nix flakes",
                    format!(
                        "experimental-features = '{features}' (needs nix-command and flakes); \
                         add them to ~/.config/nix/nix.conf"
                    ),
                )
            }
        }
        Ok(output) => Check::warn(
            "nix flakes",
            format!(
                "could not read `{}` (exit {}); ensure ~/.config/nix/nix.conf has \
                 `experimental-features = nix-command flakes`",
                cmd.display(),
                output.status
            ),
        ),
        Err(err) => Check::warn(
            "nix flakes",
            format!("could not read `{}`: {err:#}", cmd.display()),
        ),
    }
}

fn first_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_string)
}

/// The first `major.minor` number in a version line.
fn version(text: &str) -> Option<(u32, u32)> {
    for word in text.split_whitespace() {
        let word = word.trim_matches(|c: char| !c.is_ascii_digit() && c != '.');
        let mut parts = word.split('.');
        let (Some(major), Some(minor)) = (parts.next(), parts.next()) else {
            continue;
        };
        if let (Ok(major), Ok(minor)) = (major.parse(), minor.parse()) {
            return Some((major, minor));
        }
    }
    None
}
