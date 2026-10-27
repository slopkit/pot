use std::path::{Path, PathBuf};

use pot::config::Manifest;

fn fixture_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

#[test]
fn load_reads_explicit_values_and_applies_defaults() {
    let root = fixture_root();
    let m = Manifest::load(&root).expect("fixture parses");

    assert_eq!(m.root, root);
    assert_eq!(m.stack.default_branch, "main");

    let rig = &m.repos["rig"];
    assert_eq!(rig.url, "git@gitlab.techtailors.net:slopkit/rig.git");
    assert_eq!(rig.clone, root.join("clones/rig"));
    assert_eq!(rig.base_ref, "develop");

    let ui = &m.repos["ui"];
    assert_eq!(ui.clone, root.join("repos/ui"));
    assert_eq!(ui.base_ref, "main");

    let api = &m.repos["api"];
    assert_eq!(api.clone, root.join("repos/api"));
    assert_eq!(api.base_ref, "main");

    assert_eq!(m.profiles["chat"].repos, vec!["rig", "ui"]);
    assert_eq!(m.profiles["chat"].devenv_dir, root.join("envs/chat"));
    assert_eq!(m.profiles["web"].devenv_dir, root.join("profiles/web"));
}

#[test]
fn profile_resolves_repos_in_profile_order() {
    let root = fixture_root();
    let m = Manifest::load(&root).expect("fixture parses");

    let chat = m.profile("chat").expect("chat exists");
    assert_eq!(chat.name, "chat");
    assert_eq!(chat.devenv_dir, root.join("envs/chat"));
    let names: Vec<&str> = chat.repos.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, vec!["rig", "ui"]);
    assert_eq!(chat.repos[0].clone, root.join("clones/rig"));
    assert_eq!(chat.repos[0].base_ref, "develop");
    assert_eq!(chat.repos[1].clone, root.join("repos/ui"));
    assert_eq!(chat.repos[1].base_ref, "main");

    let web = m.profile("web").expect("web exists");
    let names: Vec<&str> = web.repos.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, vec!["ui", "api"]);
    assert_eq!(web.devenv_dir, root.join("profiles/web"));
}

#[test]
fn unknown_profile_is_a_usage_error_listing_known_names() {
    let m = Manifest::load(&fixture_root()).expect("fixture parses");

    let err = m.profile("nope").expect_err("nope does not exist");
    let msg = err.to_string();
    assert!(msg.contains("unknown profile 'nope'"), "{msg}");
    assert!(msg.contains("chat, web"), "{msg}");
    assert!(
        msg.contains(&fixture_root().join("pot.toml").display().to_string()),
        "{msg}"
    );
    assert!(pot::config::is_usage_error(&err));
}

#[test]
fn unknown_repo_in_a_profile_is_a_usage_error_listing_known_names() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(
        dir.path().join("pot.toml"),
        r#"
[stack]
default_branch = "main"

[repos.api]
url = "git@example.com:api.git"

[repos.ui]
url = "git@example.com:ui.git"

[profiles.edge]
repos = ["ui", "ghost"]
"#,
    )
    .expect("write manifest");

    let m = Manifest::load(dir.path()).expect("manifest parses");
    let err = m.profile("edge").expect_err("ghost does not exist");
    let msg = err.to_string();
    assert!(msg.contains("unknown repo 'ghost'"), "{msg}");
    assert!(msg.contains("api, ui"), "{msg}");
    assert!(
        msg.contains(&dir.path().join("pot.toml").display().to_string()),
        "{msg}"
    );
    assert!(pot::config::is_usage_error(&err));
}

#[test]
fn missing_manifest_names_the_path_and_is_a_usage_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("stack");
    let manifest_path = root.join("pot.toml");

    let err = Manifest::load(&root).expect_err("no pot.toml exists");
    let msg = err.to_string();
    assert!(msg.contains(&manifest_path.display().to_string()), "{msg}");
    assert!(pot::config::is_usage_error(&err));
}

#[test]
fn discover_walks_up_to_the_manifest_root() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("stack");
    let nested = root.join("a/b/c");
    std::fs::create_dir_all(&nested).expect("nested dirs");
    std::fs::write(
        root.join("pot.toml"),
        "[stack]\ndefault_branch = \"trunk\"\n",
    )
    .expect("write manifest");

    let m = Manifest::discover(&nested).expect("walks up");
    assert_eq!(m.root, root);
    assert_eq!(m.stack.default_branch, "trunk");
}
