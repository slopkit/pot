//! Command line surface.

use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(name = "pot", version, about = "Stack orchestrator")]
pub struct Args {
    /// Suppress progress; errors still print. `POT_QUIET=1` does the same.
    #[arg(long, global = true)]
    pub quiet: bool,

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
    /// Clone the canonical repos a profile needs, if missing
    Clone {
        profile: String,
        /// Print the clone commands without creating anything
        #[arg(long = "dry-run")]
        dry_run: bool,
    },
    /// Check this host and stack before the first `pot up`
    Doctor {
        /// Emit one JSON report instead of the aligned lines
        #[arg(long)]
        json: bool,
    },
    /// Verify the stack against canonical refs
    Ci { profile: String },
    /// List profiles and threads
    Ls,
}
