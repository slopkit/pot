use std::path::Path;
use std::process::ExitCode;

use anyhow::{bail, Result};
use clap::Parser;
use pot::cli::{Args, Command};
use pot::config::Manifest;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("pot: {err:#}");
            if pot::config::is_usage_error(&err) {
                ExitCode::from(2)
            } else {
                ExitCode::from(1)
            }
        }
    }
}

fn run() -> Result<()> {
    let args = Args::parse();
    match args.command {
        Command::Up {
            profile,
            thread,
            branch,
            base,
            dry_run,
        } => pot::up::up(
            &manifest()?,
            &profile,
            thread.as_deref(),
            branch.as_deref(),
            base.as_deref(),
            dry_run,
            &pot::exec::SystemRunner,
            &pot::exec::SystemExec,
        ),
        Command::Down { profile, thread } => pot::down::down(
            &manifest()?,
            &profile,
            thread.as_deref(),
            &pot::exec::SystemRunner,
        ),
        Command::Status { thread, json } => pot::status::status(
            &manifest()?,
            thread.as_deref(),
            json,
            &pot::exec::SystemRunner,
        ),
        Command::Clean { .. } => bail!("clean is not implemented"),
        Command::Ci { .. } => bail!("ci is not implemented"),
        Command::Ls => bail!("ls is not implemented"),
    }
}

/// The manifest root: `POT_ROOT`, else walk up from the working directory.
fn manifest() -> Result<Manifest> {
    match std::env::var_os("POT_ROOT") {
        Some(root) => Manifest::load(Path::new(&root)),
        None => Manifest::discover(&std::env::current_dir()?),
    }
}
