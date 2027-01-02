use std::path::Path;
use std::process::ExitCode;

use anyhow::Result;
use clap::Parser;
use pot::cli::{Args, Command};
use pot::config::{is_usage_error, ConfigError, Manifest};
use pot::layout::Layout;
use pot::progress::Progress;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let telemetry = pot::telemetry::telemetry();
    let command = pot::telemetry::command(&args);
    let code = telemetry.run(&args, &command, || {
        let args = Args::parse();
        if let Command::Analytics { action } = &args.command {
            return telemetry.command(action.as_deref());
        }
        exit_code(run(args))
    });
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}

/// Print an error the way pot always has and name its exit code: 2 for usage
/// errors, 1 for the rest.
fn exit_code(result: Result<()>) -> i32 {
    match result {
        Ok(()) => 0,
        Err(err) => {
            eprintln!("pot: {err:#}");
            if let Some(config) = err.downcast_ref::<ConfigError>() {
                if let Some(hint) = config.hint() {
                    eprintln!("pot: hint: {hint}");
                }
            }
            if is_usage_error(&err) {
                2
            } else {
                1
            }
        }
    }
}

fn run(args: Args) -> Result<()> {
    if let Command::Twig { args } = &args.command {
        let cwd = std::env::current_dir()?;
        let code = git_twig::run(&cwd, args)?;
        std::process::exit(code);
    }
    let progress = Progress::new(args.quiet);
    let runner = pot::exec::SystemRunner;
    let exe = pot::exec::SystemExec;
    if let Command::FetchDevenv { from } = &args.command {
        return pot::devenv::fetch_command(from.as_deref(), &progress, &runner);
    }
    let (m, layout) = stack(&progress)?;
    // Every command that works on threads needs the new layout; `migrate`
    // makes it, and `doctor`, `clone` and `ci` do not read threads.
    if !matches!(
        args.command,
        Command::Migrate { .. }
            | Command::Doctor { .. }
            | Command::Clone { .. }
            | Command::Ci { .. }
    ) {
        layout.refuse_legacy()?;
    }
    match args.command {
        Command::Up {
            profile,
            thread,
            branch,
            base,
            dry_run,
        } => pot::up::up(
            &m,
            &layout,
            &profile,
            thread.as_deref(),
            branch.as_deref(),
            base.as_deref(),
            dry_run,
            &progress,
            &runner,
            &exe,
        ),
        Command::New {
            thread,
            profile,
            branch,
            pile,
            base,
            dry_run,
        } => pot::new::new(
            &m,
            &layout,
            &thread,
            profile.as_deref(),
            branch.as_deref(),
            pile.as_deref(),
            base.as_deref(),
            dry_run,
            &progress,
            &runner,
        ),
        Command::Migrate { keep, dry_run } => {
            pot::migrate::migrate(&m, &layout, keep.as_deref(), dry_run, &progress, &runner)
        }
        Command::Down { profile, thread } => {
            pot::down::down(&m, &layout, &profile, thread.as_deref(), &progress, &runner)
        }
        Command::Status {
            thread,
            all,
            landing,
            json,
        } => pot::status::status(
            &m,
            &layout,
            thread.as_deref(),
            all,
            landing,
            json,
            &progress,
            &runner,
        ),
        Command::Open { thread } => {
            pot::pile::open(&layout, thread.as_deref(), &progress, &runner, &exe)
        }
        Command::Clean {
            thread,
            dry_run,
            force,
        } => pot::clean::clean(&m, &layout, &thread, dry_run, force, &progress, &runner),
        Command::Clone { profile, dry_run } => {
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
            &m,
            &layout,
            profile.as_deref(),
            repo.as_deref(),
            all,
            dry_run,
            &progress,
            &runner,
        ),
        Command::Doctor { json } => pot::doctor::doctor(&m, &layout, json, &runner),
        Command::Ci { profile } => pot::ci::ci(&m, &profile, &progress, &runner, &exe),
        Command::Ls => pot::ls::ls(&m, &layout),
        Command::Twig { .. } | Command::Analytics { .. } | Command::FetchDevenv { .. } => {
            unreachable!("handled before the manifest loads")
        }
    }
}

/// The manifest of the checkout pot runs in, and every checkout of the stack.
/// The canonical clones always resolve to the primary checkout.
fn stack(progress: &Progress) -> Result<(Manifest, Layout)> {
    let m = manifest(progress)?;
    let layout = Layout::discover(&m.root)?;
    let m = m.with_primary(&layout.primary);
    Ok((m, layout))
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
