//! `pot analytics [on|off]`: the opt-out needs no stack and writes only the
//! config file.

use std::process::{Command, Output};

use tempfile::TempDir;

fn analytics(home: &TempDir, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pot"))
        .arg("analytics")
        .args(args)
        .current_dir(home.path())
        .env("XDG_CONFIG_HOME", home.path().join("config"))
        .env("XDG_DATA_HOME", home.path().join("data"))
        .env_remove("DO_NOT_TRACK")
        .env_remove("SLOPKIT_ANALYTICS")
        .env_remove("POT_ROOT")
        .output()
        .expect("run pot")
}

fn stdout(output: &Output) -> String {
    assert!(output.status.success(), "{output:?}");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn off_is_remembered_in_the_config_dir() {
    let home = TempDir::new().unwrap();
    assert_eq!(stdout(&analytics(&home, &[])), "analytics: on\n");
    assert_eq!(stdout(&analytics(&home, &["off"])), "analytics: off\n");
    assert_eq!(stdout(&analytics(&home, &[])), "analytics: off\n");
    let config = home.path().join("config/pot/analytics.toml");
    assert_eq!(
        std::fs::read_to_string(config).unwrap(),
        "enabled = false\n"
    );
    // The command itself never records, so no installation id appears.
    assert!(!home.path().join("data/pot").exists());
}

#[test]
fn rejects_other_actions_as_a_usage_error() {
    let home = TempDir::new().unwrap();
    let output = analytics(&home, &["maybe"]);
    assert_eq!(output.status.code(), Some(2));
}
