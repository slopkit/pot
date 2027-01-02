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
    /// Clones missing canonical repos, creates or reuses the thread's worktree
    /// of each repo, then runs devenv in the thread's `.pot` project. Each
    /// thread has its own checkout of the stack, process manager, ports, and
    /// `.devenv` state.
    Up {
        /// Profile declared in pot.toml
        profile: String,
        /// Thread name. Default: the thread of the checkout pot runs in. A
        /// name no checkout holds is created under `threads_dir` first.
        /// Letters, digits, '.', '_' and '-' only; no leading dot.
        #[arg(long)]
        thread: Option<String>,
        /// Branch created or resumed in every repo. Default: the branch the
        /// thread's repos already share, else the checkout's own branch, else
        /// `stack/<THREAD>`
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
    /// Give a thread its own checkout of the stack
    ///
    /// Adds a worktree of the stack repo at `<threads_dir>/<THREAD>` on
    /// `stack/<THREAD>`, from the primary checkout's HEAD. With `--profile`,
    /// also creates the profile's repo worktrees and seeds them, without
    /// starting devenv. Prints the new checkout's path.
    New {
        /// Thread name. Letters, digits, '.', '_' and '-' only; no leading dot.
        thread: String,
        /// Also create this profile's repo worktrees
        #[arg(long)]
        profile: Option<String>,
        /// Branch for the repo worktrees. Default: `stack/<THREAD>`
        #[arg(long, requires = "profile")]
        branch: Option<String>,
        /// Check out this Pile Thread: its id, the end of its id, its address
        /// or its branch. Uses its branch in every repo, with the commits it
        /// already has. Needs Pile's command line `pile`, signed in
        #[arg(
            long,
            value_name = "PILE_THREAD",
            requires = "profile",
            conflicts_with = "branch"
        )]
        pile: Option<String>,
        /// Ref the repo branches start from. Default: each repo's `ref`
        #[arg(long, requires = "profile")]
        base: Option<String>,
        /// Print the commands without creating anything
        #[arg(long = "dry-run")]
        dry_run: bool,
    },
    /// Move threads from the old `threads/<thread>` layout into checkouts
    ///
    /// Each thread gets its own checkout of the stack: one that holds only
    /// that thread keeps it in place, the others move to `threads_dir`.
    /// Worktrees move with `git worktree move`, so branches, commits, and
    /// uncommitted changes stay. A canonical clone found outside the primary
    /// checkout moves into it. Refuses a running thread, a worktree mid-rebase
    /// or with submodules, and any target that already exists.
    Migrate {
        /// The thread that stays in a checkout holding several (or that
        /// becomes the primary checkout's thread)
        #[arg(long)]
        keep: Option<String>,
        /// Print every move and command without changing anything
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
        /// Thread to stop. Default: the thread of the checkout pot runs in
        #[arg(long)]
        thread: Option<String>,
    },
    /// Show one row per repo of a thread
    ///
    /// With no argument, reports the thread of the checkout pot runs in, or
    /// every thread from a primary checkout that holds none. Each row names
    /// its thread.
    Status {
        /// Thread to report. Default: the current checkout's thread, else all
        /// threads
        #[arg(conflicts_with = "all")]
        thread: Option<String>,
        /// Report every thread
        #[arg(long)]
        all: bool,
        /// Also ask Pile what the thread's Pile Thread waits for before it
        /// lands. Needs Pile's command line `pile`, signed in, and the network
        #[arg(long)]
        landing: bool,
        /// Emit one JSON array. Each row includes `thread`
        #[arg(long)]
        json: bool,
    },
    /// Open the thread's page on its Pile server
    ///
    /// Prints the address of the Pile Thread that the thread's branch belongs
    /// to, and opens it in the browser when run in a terminal. Needs Pile's
    /// command line `pile`, signed in.
    Open {
        /// Thread to open. Default: the thread of the checkout pot runs in
        thread: Option<String>,
    },
    /// Remove a thread's worktrees, branches, and checkout
    ///
    /// A thread root goes entirely: repo worktrees and branches, then the
    /// checkout and its stack branch (kept when not merged). The primary
    /// checkout's thread switches the canonical clones back to their refs.
    /// Refuses dirty worktrees and branches with commits not on the ref until
    /// `--force` is set. Work already on `origin/<ref>` counts as merged even
    /// when the local ref is behind; `clean` fetches that ref to check. Refuses while the thread's stack is running; run
    /// `pot down` first.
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
    /// Read-only. Checks pot.toml, git 2.38 or newer, which devenv `pot up`
    /// runs (2.4 or newer) and where it comes from, profile directories, and
    /// canonical clones. Names the command that fixes each failure.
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
    /// selected repo onto it. A clone on a thread branch moves its `ref`
    /// without a checkout. Refuses dirty or mid-rebase worktrees, a dirty
    /// canonical clone on its `ref`, a detached clone, and a local ref with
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
    /// List profiles and threads, with each thread's checkout
    Ls,
    /// Fetch the devenv this pot version was tested with
    ///
    /// pot runs `POT_DEVENV`, else a devenv 2.4 or newer on PATH, else the one
    /// it fetched, and fetches that one on the first `pot up` that needs it.
    /// This command does it ahead of time, and needs no pot.toml. The
    /// download is checked like an update of pot itself: its checksums and the
    /// signature of the release key. Prints the path of the fetched devenv.
    /// `POT_OFFLINE=1` forbids every fetch from an address, this one too.
    #[command(name = "fetch-devenv")]
    FetchDevenv {
        /// A downloaded `pot-devenv-linux-amd64` with its `.sig` beside it,
        /// for a host without network, or the address of a mirror. Default:
        /// the release's address, or `POT_DEVENV_URL`
        #[arg(long)]
        from: Option<String>,
    },
    /// Show or change anonymous command telemetry
    ///
    /// pot sends one event per command: an anonymous installation ID, the
    /// command name, exit code, duration, pot version, OS and architecture,
    /// and whether it ran in CI. Never arguments, paths, or file contents.
    /// `DO_NOT_TRACK=1` or `SLOPKIT_ANALYTICS=off` also turn it off.
    Analytics {
        /// `on` or `off`. Default: print the current setting
        #[arg(value_parser = ["on", "off"])]
        action: Option<String>,
    },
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
