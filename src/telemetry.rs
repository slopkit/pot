//! Anonymous command telemetry: one `cli.command.completed` event per command.
//!
//! The command path comes from [`KNOWN_PATHS`], never from arguments. Opt out
//! with `pot analytics off`, `DO_NOT_TRACK=1` or `SLOPKIT_ANALYTICS=off`.

use slopkit_analytics::cli::{command_path, CliTelemetry};

/// Public write key for the hosted collector; it can only append events.
pub const WRITE_KEY: &str = "sk_6740c26539eaf391f80516df050c67942dfa337077a076b1";

/// Every command path pot records. `__twig` is internal and `analytics`
/// never records.
pub const KNOWN_PATHS: &[&str] = &[
    "up",
    "new",
    "migrate",
    "down",
    "status",
    "clean",
    "clone",
    "pull",
    "doctor",
    "ci",
    "ls",
    "open",
    "fetch-devenv",
];

/// pot's telemetry settings.
pub fn telemetry() -> CliTelemetry {
    CliTelemetry::new("pot", env!("CARGO_PKG_VERSION"), WRITE_KEY)
}

/// The recorded command for `args` (without the program name).
pub fn command(args: &[String]) -> String {
    command_path(args, KNOWN_PATHS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| word.to_string()).collect()
    }

    #[test]
    fn command_keeps_the_subcommand_and_drops_arguments() {
        assert_eq!(
            command(&args(&["--quiet", "up", "chat", "--thread", "secret"])),
            "up"
        );
        assert_eq!(command(&args(&["status", "--all", "--json"])), "status");
        assert_eq!(command(&args(&["pull", "chat", "rig"])), "pull");
        assert_eq!(command(&args(&["__twig", "new", "x"])), "");
        assert_eq!(command(&args(&["/home/me/stack"])), "");
    }
}
