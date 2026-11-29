use std::path::Path;
use std::process::ExitCode;

use anyhow::Result;
use clap::Parser;
use pot::cli::{Args, Command};
use pot::config::{is_usage_error, ConfigError, Manifest};
use pot::progress::Progress;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("pot: {err:#}");
            if let Some(config) = err.downcast_ref::<ConfigError>() {
                if let Some(hint) = config.hint() {
                    eprintln!("pot: hint: {hint}");
                }
            }
            if is_usage_error(&err) {
                ExitCode::from(2)
            } else {
                ExitCode::from(1)
            }
        }
    }
}

fn run() -> Result<()> {
    let args = Args::parse();
    if let Command::Twig { args } = &args.command {
        let cwd = std::env::current_dir()?;
        let code = git_twig::run(&cwd, args)?;
        std::process::exit(code);
    }
    let progress = Progress::new(args.quiet);
    let runner = pot::exec::SystemRunner;
    let exe = pot::exec::SystemExec;
    match args.command {
        Command::Up {
            profile,
            thread,
            branch,
            base,
            dry_run,
        } => pot::up::up(
            &manifest(&progress)?,
            &profile,
            thread.as_deref(),
            branch.as_deref(),
            base.as_deref(),
            dry_run,
            &progress,
            &runner,
            &exe,
        ),
        Command::Down { profile, thread } => pot::down::down(
            &manifest(&progress)?,
            &profile,
            thread.as_deref(),
            &progress,
            &runner,
        ),
        Command::Status { thread, json } => pot::status::status(
            &manifest(&progress)?,
            thread.as_deref(),
            json,
            &progress,
            &runner,
        ),
        Command::Clean {
            thread,
            dry_run,
            force,
        } => pot::clean::clean(
            &manifest(&progress)?,
            &thread,
            dry_run,
            force,
            &progress,
            &runner,
        ),
        Command::Clone { profile, dry_run } => {
            let m = manifest(&progress)?;
            let summary = pot::clone::ensure_profile(&m, &profile, &progress, &runner, dry_run)?;
            if !dry_run {
                progress.info(format!(
                    "canonical clones: {} cloned, {} already present",
                    summary.cloned, summary.reused
                ));
            }
            Ok(())
        }
        Command::Pull {
            profile,
            repo,
            all,
            dry_run,
        } => pot::pull::pull(
            &manifest(&progress)?,
            profile.as_deref(),
            repo.as_deref(),
            all,
            dry_run,
            &progress,
            &runner,
        ),
        Command::Doctor { json } => pot::doctor::doctor(&manifest(&progress)?, json, &runner),
        Command::Ci { profile } => {
            pot::ci::ci(&manifest(&progress)?, &profile, &progress, &runner, &exe)
        }
        Command::Ls => pot::ls::ls(&manifest(&progress)?),
        Command::Twig { .. } => unreachable!("handled before the manifest loads"),
    }
}

/// The manifest root: `POT_ROOT`, else walk up from the working directory.
/// Deprecations found while loading are printed once, as warnings.
fn manifest(progress: &Progress) -> Result<Manifest> {
    let m = match std::env::var_os("POT_ROOT") {
        Some(root) => Manifest::load(Path::new(&root))?,
        None => Manifest::discover(&std::env::current_dir()?)?,
    };
    for warning in &m.warnings {
        progress.warn(warning);
    }
    Ok(m)
}
