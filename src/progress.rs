//! Human progress for the long, quiet parts of a pot command.
//!
//! Two shapes, chosen by the terminal:
//!
//! * a TTY gets a small animated line with the current action, its phase and
//!   elapsed time;
//! * a pipe (agents, CI, `2>log`) gets one plain line per action, plus the
//!   command that is about to run.
//!
//! Either way the log goes to stderr. stdout stays reserved for the table,
//! JSON, and the `--dry-run` command list, so `pot status --json` and shell
//! pipelines keep working.

use std::fmt::Display;
use std::io::{self, IsTerminal, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::Result;

use crate::exec::{Cmd, Output, Runner};

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
const FRAME: Duration = Duration::from_millis(120);

/// Progress reporter shared by every command.
pub struct Progress {
    quiet: bool,
    tui: bool,
    color: bool,
}

impl Progress {
    /// `quiet` is the `--quiet` flag; `POT_QUIET` and `POT_NO_TUI` are also
    /// honoured so scripts can opt out without changing argv.
    pub fn new(quiet: bool) -> Progress {
        let quiet = quiet || env_set("POT_QUIET");
        let tui = !quiet
            && std::io::stderr().is_terminal()
            && !env_set("POT_NO_TUI")
            && std::env::var("TERM")
                .map(|term| term != "dumb")
                .unwrap_or(true);
        let color = tui && !env_set("NO_COLOR");
        Progress { quiet, tui, color }
    }

    pub fn is_quiet(&self) -> bool {
        self.quiet
    }

    /// A numbered phase, e.g. `[2/4] repo rig`.
    pub fn phase(&self, index: usize, total: usize, label: impl Display) {
        if self.quiet {
            return;
        }
        if self.tui {
            eprintln!("{} [{index}/{total}] {label}", self.paint("1;36", "▸"));
        } else {
            eprintln!("pot: [{index}/{total}] {label}");
        }
    }

    /// A detail line inside the current phase.
    pub fn info(&self, message: impl Display) {
        if self.quiet {
            return;
        }
        if self.tui {
            eprintln!("  {message}");
        } else {
            eprintln!("pot:   {message}");
        }
    }

    /// A warning that survives `--quiet`: the user asked for less noise, not
    /// less truth.
    pub fn warn(&self, message: impl Display) {
        if self.tui {
            eprintln!("{} {message}", self.paint("1;33", "⚠"));
        } else {
            eprintln!("pot: warning: {message}");
        }
    }

    /// Print a command without running it (dry runs and the final exec).
    pub fn command(&self, cmd: &Cmd) {
        if self.quiet {
            return;
        }
        if self.tui {
            eprintln!("  {} {}", self.paint("2", "$"), cmd.display());
        } else {
            eprintln!("pot:   $ {}", cmd.display());
        }
    }

    /// Run one subprocess with an animated or plain action line.
    ///
    /// The caller supplies the human label; the command line itself is shown
    /// in plain mode and implied by the label in TUI mode.
    pub fn run(&self, runner: &dyn Runner, cmd: &Cmd, label: impl Into<String>) -> Result<Output> {
        self.timed(label.into(), Some(cmd), || runner.run(cmd))
    }

    /// Run long work that is not a subprocess (a download) with the same
    /// action line: a spinner with elapsed time on a terminal, a line now and
    /// one every 15 seconds in a log.
    pub fn task<T>(&self, label: impl Into<String>, work: impl FnOnce() -> Result<T>) -> Result<T> {
        self.timed(label.into(), None, work)
    }

    fn timed<T>(
        &self,
        label: String,
        cmd: Option<&Cmd>,
        work: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        if self.quiet {
            return work();
        }

        if !self.tui {
            eprintln!("pot: {label}");
            if let Some(cmd) = cmd {
                eprintln!("pot:   $ {}", cmd.display());
            }
            let start = Instant::now();
            let stop = Arc::new(AtomicBool::new(false));
            let (handle, heartbeat) = spawn_heartbeat(label.clone(), Arc::clone(&stop));
            let result = work();
            stop.store(true, Ordering::Relaxed);
            heartbeat.unpark();
            join(handle);
            self.finish_plain(&label, start.elapsed(), result.is_ok());
            return result;
        }

        self.clear_line();
        let stop = Arc::new(AtomicBool::new(false));
        let handle = self.spawn_spinner(label.clone(), Arc::clone(&stop));
        let start = Instant::now();
        let result = work();
        stop.store(true, Ordering::Relaxed);
        join(handle);
        self.finish_tui(&label, start.elapsed(), result.is_ok());
        result
    }

    /// Clear an in-flight TUI line before handing the terminal to a child.
    pub fn finish(&self) {
        if self.tui {
            self.clear_line();
        }
    }

    fn finish_plain(&self, label: &str, elapsed: Duration, ok: bool) {
        let status = if ok { "ok" } else { "failed" };
        eprintln!("pot:   {status} in {:.1}s", elapsed.as_secs_f64());
        if !ok {
            eprintln!("pot:   last action: {label}");
        }
    }

    fn finish_tui(&self, label: &str, elapsed: Duration, ok: bool) {
        self.clear_line();
        let mark = if ok {
            self.paint("1;32", "✔")
        } else {
            self.paint("1;31", "✖")
        };
        eprintln!("{mark} {label} · {:.1}s", elapsed.as_secs_f64());
    }

    fn spawn_spinner(&self, label: String, stop: Arc<AtomicBool>) -> JoinHandle<()> {
        let color = self.color;
        thread::spawn(move || {
            let start = Instant::now();
            let mut frame = 0;
            while !stop.load(Ordering::Relaxed) {
                let mark = if color {
                    format!("\x1b[36m{}\x1b[0m", SPINNER[frame % SPINNER.len()])
                } else {
                    SPINNER[frame % SPINNER.len()].to_string()
                };
                eprint!(
                    "\r\x1b[2K{mark} {label} · {:.1}s",
                    start.elapsed().as_secs_f64()
                );
                let _ = io::stderr().flush();
                frame += 1;
                thread::sleep(FRAME);
            }
        })
    }

    fn clear_line(&self) {
        eprint!("\r\x1b[2K");
        let _ = io::stderr().flush();
    }

    fn paint(&self, style: &str, text: &str) -> String {
        if self.color {
            format!("\x1b[{style}m{text}\x1b[0m")
        } else {
            text.to_string()
        }
    }
}

impl Default for Progress {
    fn default() -> Progress {
        Progress::new(false)
    }
}

/// Long child processes in a captured log still need a sign of life.
fn spawn_heartbeat(label: String, stop: Arc<AtomicBool>) -> (JoinHandle<()>, std::thread::Thread) {
    let handle = thread::spawn(move || {
        let mut total = Duration::ZERO;
        loop {
            thread::park_timeout(Duration::from_secs(15));
            if stop.load(Ordering::Relaxed) {
                break;
            }
            total += Duration::from_secs(15);
            eprintln!("pot:   still running ({}s): {label}", total.as_secs());
        }
    });
    let thread = handle.thread().clone();
    (handle, thread)
}

fn join(handle: JoinHandle<()>) {
    let _ = handle.join();
}

fn env_set(key: &str) -> bool {
    match std::env::var_os(key) {
        Some(value) => !value.is_empty() && value != "0",
        None => false,
    }
}
