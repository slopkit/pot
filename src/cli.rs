//! Command line surface.

use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(
    name = "pot",
    version,
    about = "Per-thread workspaces for multi-repo stacks"
)]
pub struct Args {
    /// Suppress progress; errors still print. `POT_QUIET=1` does the same.
    #[arg(long, global = true)]
    pub quiet: bool,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Materialize a thread and start its stack
    ///
    /// Clones missing canonical repos, creates or reuses one worktree per repo,
    /// then runs devenv in the thread's own project directory. Each thread has
    /// its own process manager, ports, and `.devenv` state.
    Up {
        /// Profile declared in pot.toml
        profile: String,
        /// Thread name. Default: the profile name. Letters, digits, '.', '_'
        /// and '-' only; no leading dot.
        #[arg(long)]
        thread: Option<String>,
        /// Branch created or resumed in every repo. Default: `stack/<THREAD>`
        #[arg(long)]
        branch: Option<String>,
        /// Ref to branch from when creating. Default: each repo's `ref`, then
        /// `[stack].default_branch`
        #[arg(long)]
        base: Option<String>,
        /// Print the commands without cloning, writing worktrees, or starting
        /// devenv. Still reads `git worktree list` to choose create or resume
        #[arg(long = "dry-run")]
        dry_run: bool,
    },
    /// Stop a thread's stack, keeping its worktrees
    ///
    /// Stops the devenv process manager for one thread. Worktrees, branches,
    /// and the thread's project directory stay on disk.
    Down {
        /// Profile declared in pot.toml
        profile: String,
        /// Thread to stop. Default: the thread containing the current
        /// directory, else the profile name
        #[arg(long)]
        thread: Option<String>,
    },
    /// Show one row per repo of a thread
    ///
    /// With no argument, reports the thread containing the current directory,
    /// or every thread when run from the stack root. Each row names its thread.
    Status {
        /// Thread to report. Default: the thread containing the current
        /// directory, else all threads
        thread: Option<String>,
        /// Emit one JSON array. Each row includes `thread`
        #[arg(long)]
        json: bool,
    },
    /// Remove a thread's worktrees, branches, and project directory
    ///
    /// Refuses dirty worktrees and branches with commits not on the default
    /// branch until `--force` is set. Refuses while the thread's stack is
    /// running; run `pot down` first.
    Clean {
        /// Thread to remove
        thread: String,
        /// Print the commands without removing anything
        #[arg(long = "dry-run")]
        dry_run: bool,
        /// Remove dirty worktrees and branches with commits not on the default
        /// branch
        #[arg(long)]
        force: bool,
    },
    /// Clone the canonical repos a profile needs, if missing
    ///
    /// Creates `repos/<name>` (or the manifest's `clone` path) with
    /// `git clone <url> <path>`. `pot up` and `pot ci` do the same
    /// automatically.
    Clone {
        /// Profile declared in pot.toml
        profile: String,
        /// Print the git clone commands without creating anything
        #[arg(long = "dry-run")]
        dry_run: bool,
    },
    /// Check this host and stack before the first `pot up`
    ///
    /// Read-only. Checks pot.toml, git 2.38 or newer, devenv 2.4 or newer, profile
    /// directories, and canonical clones. Names the command that fixes each
    /// failure.
    Doctor {
        /// Emit one JSON report instead of the aligned lines
        #[arg(long)]
        json: bool,
    },
    /// Verify the stack against canonical refs
    ///
    /// Creates missing canonical clones, then runs `devenv test` in the
    /// profile directory with no worktree overrides.
    Ci {
        /// Profile declared in pot.toml
        profile: String,
    },
    /// Move canonical refs to their origins and replay the threads that use
    /// them
    ///
    /// Fetches each selected repo's `ref` and fast-forwards the canonical
    /// clone to `origin/<ref>`, then rebases every thread worktree that lists a
    /// selected repo onto it. Refuses dirty or mid-rebase worktrees, a dirty
    /// canonical clone, a clone on another branch, and a local ref with
    /// commits not on its origin.
    Pull {
        /// Profile declared in pot.toml. Default: open the picker
        profile: Option<String>,
        /// One repo the profile lists. Needs a profile
        #[arg(requires = "profile", conflicts_with = "all")]
        repo: Option<String>,
        /// Every repo in the manifest, in repo-name order
        #[arg(long, conflicts_with_all = ["profile", "repo"])]
        all: bool,
        /// Print the git commands without fetching, merging, or rebasing
        #[arg(long = "dry-run")]
        dry_run: bool,
    },
    /// List profiles and threads
    Ls,
    /// Run the bundled git-twig: `pot __twig new …` is `git twig new …`
    ///
    /// Internal. `pot up` with `worktree_backend = "twig"` runs pot itself
    /// with this subcommand, so twig's output reaches pot's progress display
    /// like any other child.
    #[command(name = "__twig", hide = true)]
    Twig {
        /// Arguments for git-twig, unchanged
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<std::ffi::OsString>,
    },
}
