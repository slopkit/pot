mod helpers;

use helpers::Stack;

#[test]
fn ci_runs_devenv_test_in_the_profile_dir_without_overrides() {
    let stack = Stack::new();
    let root = stack.root();
    let devenv = stack.devenv.display().to_string();

    let out = stack.pot(&["ci", "chat"]).output().expect("run pot");

    assert!(
        out.status.success(),
        "ci: {:?}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );

    let calls = stack.calls();
    assert_eq!(calls.len(), 1, "calls: {calls:?}");
    assert_eq!(calls[0].argv, vec![devenv, "test".to_string()]);
    assert_eq!(
        calls[0].cwd,
        root.join("profiles/chat").display().to_string()
    );
    assert_eq!(calls[0].worktrunk_config, "", "devenv got the wt config");
    assert!(
        !calls[0].argv.iter().any(|arg| arg == "-o"),
        "ci passed an override: {:?}",
        calls[0].argv
    );
}

#[test]
fn ci_exit_code_follows_the_child() {
    let stack = Stack::new();

    let out = stack
        .pot(&["ci", "chat"])
        .env("FIXTURE_EXIT", "3")
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(3), "ci: {:?}", out.status);
}
