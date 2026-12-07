mod helpers;

use helpers::Stack;

#[test]
fn doctor_reports_a_working_host_and_clean_stack() {
    let stack = Stack::new();

    let out = stack.pot(&["doctor"]).output().expect("run pot");
    assert!(
        out.status.success(),
        "doctor: {:?}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );

    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("ok    pot"), "{stdout}");
    assert!(stdout.contains("ok    manifest"), "{stdout}");
    assert!(stdout.contains("ok    git"), "{stdout}");
    assert!(stdout.contains("ok    devenv"), "{stdout}");
    assert!(stdout.contains("ok    repo rig"), "{stdout}");
    assert!(stdout.contains("pot doctor:"), "{stdout}");
    assert!(!stdout.contains("FAIL"), "{stdout}");
}

#[test]
fn doctor_names_a_missing_clone_and_the_fixing_command() {
    let stack = Stack::new();
    stack.remove_clone("ui");

    let out = stack.pot(&["doctor"]).output().expect("run pot");
    assert_eq!(out.status.code(), Some(1), "doctor: {:?}", out.status);

    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("FAIL  repo ui"), "{stdout}");
    assert!(stdout.contains("pot clone chat"), "{stdout}");
    assert!(stdout.contains("1 failed"), "{stdout}");
}

#[test]
fn doctor_survives_a_missing_devenv_and_prints_the_hint() {
    let stack = Stack::new();

    let out = stack
        .pot(&["doctor"])
        .env("POT_DEVENV", stack.root().join("no-devenv"))
        .output()
        .expect("run pot");
    assert_eq!(out.status.code(), Some(1), "doctor: {:?}", out.status);

    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("FAIL  devenv"), "{stdout}");
    assert!(
        stdout.contains("nix profile add nixpkgs#devenv"),
        "{stdout}"
    );
}

#[test]
fn doctor_refuses_an_old_devenv() {
    let stack = Stack::new();

    let out = stack
        .pot(&["doctor"])
        .env("DEVENV_VERSION", "devenv 2.3.0 (x86_64-linux)")
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "doctor: {:?}", out.status);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("FAIL  devenv"), "{stdout}");
    assert!(stdout.contains("2.4 or newer"), "{stdout}");
}

#[test]
fn doctor_names_a_profile_repo_that_has_no_declaration() {
    let stack = Stack::with_manifest(
        r#"
[stack]
default_branch = "main"

[repos.rig]
url = "git@example.com:rig.git"

[profiles.chat]
repos = ["rig", "ghost"]
"#,
    );

    let out = stack.pot(&["doctor"]).output().expect("run pot");
    assert_eq!(out.status.code(), Some(1), "doctor: {:?}", out.status);

    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("FAIL  profile chat"), "{stdout}");
    assert!(stdout.contains("unknown repo(s) ghost"), "{stdout}");
}

#[test]
fn doctor_json_is_one_machine_readable_report() {
    let stack = Stack::new();

    let out = stack.pot(&["doctor", "--json"]).output().expect("run pot");
    assert!(out.status.success(), "doctor: {:?}", out.status);

    let value: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("doctor --json is valid JSON");
    assert_eq!(value["ok"], serde_json::Value::Bool(true));
    assert_eq!(value["failed"], 0);
    assert!(value["checks"].as_array().expect("checks array").len() >= 5);
}

#[test]
fn doctor_refuses_a_git_older_than_2_38() {
    let stack = Stack::new();

    let out = stack
        .pot(&["doctor"])
        .env("GIT_VERSION", "git version 2.37.1")
        .output()
        .expect("run pot");

    assert_eq!(out.status.code(), Some(1), "doctor: {:?}", out.status);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("FAIL  git"), "{stdout}");
    assert!(stdout.contains("git 2.38 or newer"), "{stdout}");
}

#[test]
fn doctor_accepts_git_2_38() {
    let stack = Stack::new();

    let out = stack
        .pot(&["doctor"])
        .env("GIT_VERSION", "git version 2.38.0")
        .output()
        .expect("run pot");

    assert!(out.status.success(), "doctor: {:?}", out.status);
}

#[test]
fn doctor_warns_about_a_leftover_worktrunk_config() {
    let stack = Stack::new();
    std::fs::write(stack.root().join(".pot/worktrunk.toml"), "").expect("write");

    let out = stack.pot(&["doctor"]).output().expect("run pot");

    assert!(out.status.success(), "a warning is not a failure");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("warn  worktrunk"), "{stdout}");
    assert!(stdout.contains("worktrunk.toml"), "{stdout}");
}

#[test]
fn doctor_warns_that_a_stack_root_outside_git_holds_one_thread() {
    let stack = Stack::new();

    let out = stack.pot(&["doctor"]).output().expect("run pot");

    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("warn  stack repo"), "{stdout}");
    assert!(stdout.contains("not a git repo"), "{stdout}");
}

#[test]
fn doctor_reports_the_stack_repo_and_its_thread_roots() {
    let stack = Stack::real();
    stack.real_root("chat");

    let out = stack.pot(&["doctor"]).output().expect("run pot");

    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("ok    stack repo"), "{stdout}");
    assert!(stdout.contains("1 thread root(s)"), "{stdout}");
    assert!(stdout.contains("ok    threads_dir"), "{stdout}");
}

#[test]
fn doctor_fails_a_threads_dir_inside_the_primary_checkout() {
    let manifest = helpers::MANIFEST.replace("[stack]\n", "[stack]\nthreads_dir = \"wt\"\n");
    let stack = Stack::with_manifest(&manifest);

    let out = stack.pot(&["doctor"]).output().expect("run pot");

    assert_eq!(out.status.code(), Some(1), "doctor: {:?}", out.status);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("FAIL  threads_dir"), "{stdout}");
    assert!(stdout.contains("inside the primary checkout"), "{stdout}");
}

#[test]
fn doctor_names_old_layout_threads_and_pot_migrate() {
    let stack = Stack::new();
    std::fs::create_dir_all(stack.root().join("threads/dev/rig")).expect("mkdir");

    let out = stack.pot(&["doctor"]).output().expect("run pot");

    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("warn  layout"), "{stdout}");
    assert!(stdout.contains("threads/dev"), "{stdout}");
    assert!(stdout.contains("pot migrate"), "{stdout}");
}
