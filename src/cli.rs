//! Command line surface.

use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(name = "pot", version, about = "Stack orchestrator")]
pub struct Args {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Materialize a thread and start the stack
    Up {
        profile: String,
        #[arg(long)]
        thread: Option<String>,
        #[arg(long)]
        branch: Option<String>,
        #[arg(long)]
        base: Option<String>,
        #[arg(long = "dry-run")]
        dry_run: bool,
    },
    /// Stop the stack, keeping the thread's worktrees
    Down {
        profile: String,
        #[arg(long)]
        thread: Option<String>,
    },
    /// Show one row per repo of a thread
    Status {
        thread: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Remove a thread's worktrees and branches
    Clean {
        thread: String,
        #[arg(long = "dry-run")]
        dry_run: bool,
        #[arg(long)]
        force: bool,
    },
    /// Verify the stack against canonical refs
    Ci { profile: String },
    /// List profiles and threads
    Ls,
}
