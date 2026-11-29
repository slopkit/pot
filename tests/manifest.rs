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

fn write_manifest(text: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("pot.toml"), text).expect("write manifest");
    dir
}

#[test]
fn an_unknown_repo_field_is_a_usage_error() {
    let dir = write_manifest(
        r#"
[stack]
default_branch = "main"

[repos.api]
url = "git@example.com:api.git"
branch = "main"
"#,
    );

    let err = Manifest::load(dir.path()).expect_err("unknown field parses");
    let msg = err.to_string();
    assert!(msg.contains("unknown field"), "{msg}");
    assert!(msg.contains("branch"), "{msg}");
    assert!(pot::config::is_usage_error(&err));
}

#[test]
fn malformed_toml_is_a_usage_error_naming_the_file() {
    let dir = write_manifest("[stack\ndefault_branch = \"main\"\n");

    let err = Manifest::load(dir.path()).expect_err("malformed manifest parses");
    let msg = err.to_string();
    assert!(msg.contains("cannot parse"), "{msg}");
    assert!(
        msg.contains(&dir.path().join("pot.toml").display().to_string()),
        "{msg}"
    );
    assert!(pot::config::is_usage_error(&err));
}

#[test]
fn an_empty_profile_is_refused() {
    let dir = write_manifest(
        r#"
[stack]
default_branch = "main"

[repos.api]
url = "git@example.com:api.git"

[profiles.empty]
repos = []
"#,
    );

    let err = Manifest::load(dir.path()).expect_err("empty profile parses");
    assert!(err.to_string().contains("lists no repos"), "{err}");
    assert!(pot::config::is_usage_error(&err));
}

#[test]
fn a_duplicate_repo_in_a_profile_is_refused() {
    let dir = write_manifest(
        r#"
[stack]
default_branch = "main"

[repos.api]
url = "git@example.com:api.git"

[profiles.web]
repos = ["api", "api"]
"#,
    );

    let err = Manifest::load(dir.path()).expect_err("duplicate repo parses");
    assert!(err.to_string().contains("lists repo 'api' twice"), "{err}");
    assert!(pot::config::is_usage_error(&err));
}

#[test]
fn a_repo_name_that_is_a_path_is_refused() {
    let dir = write_manifest(
        r#"
[stack]
default_branch = "main"

[repos."../api"]
url = "git@example.com:api.git"
"#,
    );

    let err = Manifest::load(dir.path()).expect_err("path repo parses");
    assert!(err.to_string().contains("repo name '../api'"), "{err}");
    assert!(pot::config::is_usage_error(&err));
}

#[test]
fn a_profile_name_that_is_a_path_is_refused() {
    let dir = write_manifest(
        r#"
[stack]
default_branch = "main"

[repos.api]
url = "git@example.com:api.git"

[profiles."../web"]
repos = ["api"]
"#,
    );

    let err = Manifest::load(dir.path()).expect_err("path profile parses");
    assert!(err.to_string().contains("profile name '../web'"), "{err}");
    assert!(pot::config::is_usage_error(&err));
}

#[test]
fn an_empty_url_or_ref_is_refused() {
    let dir = write_manifest(
        r#"
[stack]
default_branch = "main"

[repos.api]
url = ""
"#,
    );

    let err = Manifest::load(dir.path()).expect_err("empty url parses");
    assert!(err.to_string().contains("empty url"), "{err}");
    assert!(pot::config::is_usage_error(&err));

    let dir = write_manifest(
        r#"
[stack]
default_branch = "main"

[repos.api]
url = "git@example.com:api.git"
ref = ""
"#,
    );

    let err = Manifest::load(dir.path()).expect_err("empty ref parses");
    assert!(err.to_string().contains("empty ref"), "{err}");
    assert!(pot::config::is_usage_error(&err));
}

#[test]
fn a_clone_path_outside_the_root_is_refused() {
    let dir = write_manifest(
        r#"
[stack]
default_branch = "main"

[repos.api]
url = "git@example.com:api.git"
clone = "../api"
"#,
    );

    let err = Manifest::load(dir.path()).expect_err("escaping clone parses");
    assert!(
        err.to_string().contains("clone must be a relative path"),
        "{err}"
    );
    assert!(pot::config::is_usage_error(&err));
}

#[test]
fn a_devenv_dir_outside_the_root_is_refused() {
    let dir = write_manifest(
        r#"
[stack]
default_branch = "main"

[repos.api]
url = "git@example.com:api.git"

[profiles.web]
repos = ["api"]
devenv_dir = "/tmp/web"
"#,
    );

    let err = Manifest::load(dir.path()).expect_err("absolute devenv_dir parses");
    assert!(
        err.to_string()
            .contains("devenv_dir must be a relative path"),
        "{err}"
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

fn manifest_in(dir: &std::path::Path, profile_body: &str) -> anyhow::Result<Manifest> {
    let text = format!(
        r#"
[stack]
default_branch = "main"

[repos.rig]
url = "git@example.com:rig.git"

[profiles.chat]
repos = ["rig"]
{profile_body}
"#
    );
    std::fs::write(dir.join("pot.toml"), text).expect("write manifest");
    Manifest::load(dir)
}

#[test]
fn copy_ignored_from_is_optional() {
    let dir = tempfile::tempdir().expect("tempdir");
    let m = manifest_in(dir.path(), "").expect("parses");
    assert_eq!(m.profiles["chat"].copy_ignored_from, None);
    assert_eq!(m.profile("chat").expect("profile").copy_ignored_from, None);
}

#[test]
fn copy_ignored_from_is_kept_on_the_profile_and_the_resolved_profile() {
    let dir = tempfile::tempdir().expect("tempdir");
    let m = manifest_in(dir.path(), "copy_ignored_from = \"cache\"").expect("parses");

    assert_eq!(
        m.profiles["chat"].copy_ignored_from.as_deref(),
        Some("cache")
    );
    assert_eq!(
        m.profile("chat")
            .expect("profile")
            .copy_ignored_from
            .as_deref(),
        Some("cache")
    );
}

#[test]
fn invalid_copy_ignored_from_is_a_config_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    let err = manifest_in(dir.path(), "copy_ignored_from = \"cache/one\"")
        .expect_err("slash is not a thread name");

    assert!(err.to_string().contains("copy_ignored_from"), "err: {err}");
}

#[test]
fn copy_exclude_is_kept_on_the_resolved_profile() {
    let dir = tempfile::tempdir().expect("tempdir");
    let m = manifest_in(
        dir.path(),
        "copy_ignored_from = \"cache\"\ncopy_exclude = [\"target/\", \"*.log\"]",
    )
    .expect("parses");

    assert_eq!(
        m.profile("chat").expect("profile").copy_exclude,
        vec!["target/".to_string(), "*.log".to_string()]
    );
}

#[test]
fn copy_exclude_without_a_seed_is_a_config_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    let err = manifest_in(dir.path(), "copy_exclude = [\"target/\"]").expect_err("no seed");

    assert!(
        err.to_string()
            .contains("copy_exclude without copy_ignored_from"),
        "err: {err}"
    );
}

#[test]
fn an_invalid_copy_exclude_pattern_is_a_config_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    let err = manifest_in(
        dir.path(),
        "copy_ignored_from = \"cache\"\ncopy_exclude = [\"{a\"]",
    )
    .expect_err("bad glob");

    assert!(err.to_string().contains("copy_exclude"), "err: {err}");
}

fn manifest_with_stack(dir: &std::path::Path, stack_body: &str) -> anyhow::Result<Manifest> {
    let text = format!(
        r#"
[stack]
default_branch = "main"
{stack_body}

[repos.rig]
url = "git@example.com:rig.git"

[profiles.chat]
repos = ["rig"]
"#
    );
    std::fs::write(dir.join("pot.toml"), text).expect("write manifest");
    Manifest::load(dir)
}

#[test]
fn worktree_backend_defaults_to_git_without_a_warning() {
    let dir = tempfile::tempdir().expect("tempdir");
    let m = manifest_with_stack(dir.path(), "").expect("parses");
    assert_eq!(m.stack.worktree_backend, pot::config::WorktreeBackend::Git);
    assert!(m.warnings.is_empty(), "warnings: {:?}", m.warnings);
}

#[test]
fn worktree_backend_git_and_twig_parse_without_a_warning() {
    for (value, backend) in [
        ("git", pot::config::WorktreeBackend::Git),
        ("twig", pot::config::WorktreeBackend::Twig),
    ] {
        let dir = tempfile::tempdir().expect("tempdir");
        let m = manifest_with_stack(dir.path(), &format!("worktree_backend = \"{value}\""))
            .expect("parses");
        assert_eq!(m.stack.worktree_backend, backend);
        assert!(m.warnings.is_empty(), "{value}: {:?}", m.warnings);
    }
}

#[test]
fn worktree_backend_worktrunk_is_a_deprecated_alias_for_git() {
    let dir = tempfile::tempdir().expect("tempdir");
    let m = manifest_with_stack(dir.path(), "worktree_backend = \"worktrunk\"").expect("parses");
    assert_eq!(m.stack.worktree_backend, pot::config::WorktreeBackend::Git);
    assert_eq!(m.warnings.len(), 1, "warnings: {:?}", m.warnings);
    assert!(m.warnings[0].contains("deprecated"), "{}", m.warnings[0]);
    assert!(m.warnings[0].contains("\"git\""), "{}", m.warnings[0]);
}

#[test]
fn unknown_worktree_backend_is_a_config_error_naming_the_values() {
    let dir = tempfile::tempdir().expect("tempdir");
    let err = manifest_with_stack(dir.path(), "worktree_backend = \"gix\"")
        .expect_err("only git and twig are valid");
    let text = err.to_string();
    assert!(text.contains("worktree_backend"), "err: {text}");
    assert!(text.contains("\"git\" or \"twig\""), "err: {text}");
}
