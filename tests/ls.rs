mod helpers;

use helpers::Stack;

const MANIFEST: &str = r#"
[stack]
default_branch = "main"

[repos.rig]
url = "git@example.com:rig.git"

[repos.ui]
url = "git@example.com:ui.git"

[repos.api]
url = "git@example.com:api.git"

[profiles.chat]
repos = ["rig", "ui"]

[profiles.web]
repos = ["ui", "api"]
"#;

#[test]
fn ls_lists_profiles_and_threads_sorted() {
    let stack = Stack::with_manifest(MANIFEST);
    stack.thread("beta", &["ui"]);
    stack.thread("alpha", &["rig", "ui"]);

    let out = stack.pot(&["ls"]).output().expect("run pot");

    assert!(
        out.status.success(),
        "ls: {:?}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );

    let expected = format!(
        "profiles:\n\
         \x20 chat  rig, ui\n\
         \x20 web  ui, api\n\
         threads:\n\
         \x20 alpha  2  {}\n\
         \x20 beta  1  {}\n",
        stack.thread_root("alpha").display(),
        stack.thread_root("beta").display()
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout), expected);
    assert!(stack.calls().is_empty(), "ls ran a subprocess");
}

#[test]
fn ls_shows_the_primary_checkout_thread_first() {
    let stack = Stack::with_manifest(MANIFEST);
    stack.thread("alpha", &["rig"]);
    stack.primary_project("chat");

    let out = stack.pot(&["ls"]).output().expect("run pot");

    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    let threads: Vec<&str> = text
        .lines()
        .skip_while(|line| *line != "threads:")
        .skip(1)
        .collect();
    assert_eq!(threads.len(), 2, "{text}");
    assert!(
        threads[0].starts_with("  stack  3  ") && threads[0].ends_with(" (primary)"),
        "{text}"
    );
    assert!(threads[1].starts_with("  alpha  1  "), "{text}");
}
