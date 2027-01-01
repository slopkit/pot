//! The two subprocess boundaries: run-and-capture, and replace-the-process.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context, Result};

/// One subprocess invocation: argv, extra environment, working directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cmd {
    pub argv: Vec<String>,
    pub env: Vec<(String, String)>,
    pub cwd: Option<PathBuf>,
}

impl Cmd {
    pub fn new(argv: Vec<String>) -> Cmd {
        Cmd {
            argv,
            env: Vec::new(),
            cwd: None,
        }
    }

    pub fn with_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Cmd {
        self.env.push((key.into(), value.into()));
        self
    }

    pub fn with_cwd(mut self, cwd: impl Into<PathBuf>) -> Cmd {
        self.cwd = Some(cwd.into());
        self
    }

    /// The command line as a human would type it.
    pub fn display(&self) -> String {
        shell_join(&self.argv)
    }

    fn command(&self) -> Result<Command> {
        let (program, args) = self.argv.split_first().context("empty command line")?;
        let mut command = Command::new(program);
        command.args(args);
        // `git -C <dir>` searches upward when `<dir>` has no repository of its
        // own. Canonical clones and thread worktrees live inside the stack
        // repo's work tree, so a missing or broken one would silently answer
        // as the stack repo. The ceiling keeps git to the directory pot names.
        if let [flag, dir, ..] = args {
            if flag == "-C" {
                if let Some(parent) = Path::new(dir).parent() {
                    command.env("GIT_CEILING_DIRECTORIES", parent);
                }
            }
        }
        for (key, value) in &self.env {
            command.env(key, value);
        }
        if let Some(cwd) = &self.cwd {
            command.current_dir(cwd);
        }
        Ok(command)
    }
}

/// A finished subprocess.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    pub status: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Output {
    pub fn success(&self) -> bool {
        self.status == 0
    }

    /// The last `lines` non-empty lines of stderr, for an error message.
    pub fn stderr_tail(&self, lines: usize) -> String {
        let all: Vec<&str> = self.stderr.lines().collect();
        let tail: Vec<&str> = all.iter().rev().take(lines).rev().copied().collect();
        tail.join("\n")
    }
}

/// The end of stderr for a failure report, which also says when there is none.
pub fn stderr_tail(output: &Output) -> String {
    let tail = output.stderr_tail(20);
    if tail.trim().is_empty() {
        "<no stderr>".to_string()
    } else {
        tail
    }
}

/// Run a command to completion and capture its output.
pub trait Runner {
    fn run(&self, cmd: &Cmd) -> Result<Output>;
}

/// Replace the current process with the command.
pub trait Exec {
    fn exec(&self, cmd: &Cmd) -> Result<()>;
}

/// Real subprocesses, capturing output.
pub struct SystemRunner;

impl Runner for SystemRunner {
    fn run(&self, cmd: &Cmd) -> Result<Output> {
        let output = cmd.command()?.output().map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                anyhow::anyhow!(
                    "`{}` is not executable\nhint: install it, or point pot at it with an environment override",
                    cmd.argv.first().map(String::as_str).unwrap_or("command")
                )
            } else {
                anyhow::Error::new(err).context(format!("cannot run `{}`", cmd.display()))
            }
        })?;
        Ok(Output {
            status: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}

/// Real process replacement, so the child owns the terminal.
pub struct SystemExec;

#[cfg(unix)]
impl Exec for SystemExec {
    fn exec(&self, cmd: &Cmd) -> Result<()> {
        use std::os::unix::process::CommandExt;

        let error = cmd.command()?.exec();
        Err(error).with_context(|| format!("cannot exec `{}`", cmd.display()))
    }
}

#[cfg(not(unix))]
impl Exec for SystemExec {
    fn exec(&self, cmd: &Cmd) -> Result<()> {
        let status = cmd
            .command()?
            .status()
            .with_context(|| format!("cannot run `{}`", cmd.display()))?;
        let code = status.code().unwrap_or(1);
        std::process::exit(code);
    }
}

/// Keep a foreground child from drawing its TUI into a pipe or a CI log.
///
/// The environment wins when the user set it, so a deliberate `DEVENV_TUI=1`
/// or `DEVENV_TUI=false` is left alone.
pub fn non_interactive(cmd: Cmd) -> Cmd {
    if std::io::stdout().is_terminal() || std::env::var_os("DEVENV_TUI").is_some() {
        cmd
    } else {
        cmd.with_env("DEVENV_TUI", "false")
    }
}

/// The command that runs git-twig: `POT_TWIG` when set (tests point it at a
/// fake), else this pot executable with its hidden `__twig` subcommand, which
/// links git-twig as a library.
pub fn twig_cmd() -> Result<Vec<String>> {
    if let Ok(program) = std::env::var("POT_TWIG") {
        return Ok(vec![program]);
    }
    let exe = std::env::current_exe().context("cannot find the pot executable to run twig")?;
    Ok(vec![exe.display().to_string(), "__twig".to_string()])
}

/// The git executable: cloning, fetching, fast-forwarding, and rebasing:
/// `POT_GIT`, else `git`.
pub fn git_bin() -> String {
    std::env::var("POT_GIT").unwrap_or_else(|_| "git".to_string())
}

/// Pile's command line, for threads that belong to a Pile Thread: `POT_PILE`,
/// else `pile`.
pub fn pile_bin() -> String {
    std::env::var("POT_PILE").unwrap_or_else(|_| "pile".to_string())
}

/// True when `program` names a file we can run: a path, or a `PATH` entry.
pub fn program_exists(program: &str) -> bool {
    let path = Path::new(program);
    if path.components().count() > 1 || path.is_absolute() {
        return path.is_file();
    }
    let Some(paths) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&paths).any(|dir| dir.join(program).is_file())
}

/// Fail before any worktree is written when a required tool is missing.
pub fn require(program: &str, hint: &str) -> Result<()> {
    if program_exists(program) {
        return Ok(());
    }
    bail!("`{program}` is not executable\nhint: {hint}")
}

pub fn require_git() -> Result<()> {
    require(
        &git_bin(),
        "install git (pot uses it to clone, fetch, and rebase) or set POT_GIT",
    )
}

/// The first non-empty line `<program> --version` prints, when it exits 0.
pub fn version_line(program: &str, runner: &dyn Runner) -> Option<String> {
    let cmd = Cmd::new(vec![program.to_string(), "--version".to_string()]);
    let output = runner.run(&cmd).ok().filter(Output::success)?;
    first_line(&output.stdout).or_else(|| first_line(&output.stderr))
}

pub fn first_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_string)
}

/// The first `major.minor` number in a version line.
pub fn version(text: &str) -> Option<(u32, u32)> {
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

/// Quote one argument so the printed line can be pasted into a shell.
pub fn shell_quote(arg: &str) -> String {
    let safe = !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:=@%+,".contains(c));
    if safe {
        arg.to_string()
    } else {
        format!("'{}'", arg.replace('\'', r#"'\''"#))
    }
}

/// Quote a whole argv.
pub fn shell_join(argv: &[String]) -> String {
    argv.iter()
        .map(|arg| shell_quote(arg))
        .collect::<Vec<_>>()
        .join(" ")
}
