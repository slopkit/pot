use std::process::ExitCode;

use anyhow::{bail, Result};
use clap::Parser;
use pot::cli::{Args, Command};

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
    let name = match &args.command {
        Command::Up { .. } => "up",
        Command::Down { .. } => "down",
        Command::Status { .. } => "status",
        Command::Clean { .. } => "clean",
        Command::Ci { .. } => "ci",
        Command::Ls => "ls",
    };
    bail!("{name} is not implemented")
}
