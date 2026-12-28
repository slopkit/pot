//! Pile Threads: how a local thread is tied to the Thread it belongs to on a
//! Pile server.
//!
//! The branch is the tie. Pile names a Thread's branch
//! `thread/<title>-<end of its id>` and takes a push of that name into the
//! Thread, also from a repository the Thread did not have. pot uses one branch
//! name in every repo of a thread, so it needs no record of its own, and a
//! repo that is still on another server is simply not part of the answer.
//!
//! pot does not speak to the server itself. It runs the `pile` program in one
//! of the thread's worktrees: `pile` finds server and repository from the
//! remote, and it holds the sign-in.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

use crate::clone;
use crate::config::{ConfigError, Manifest};
use crate::exec::{self, Cmd, Exec, Output, Runner};
use crate::git;
use crate::layout::{Layout, Root};
use crate::progress::Progress;
use crate::thread::{self, Row};

/// `pile` was used the wrong way: here, no server or repository is known.
const WRONG_USE: i32 = 2;
/// The Thread is not there, or not for this person to see.
const NOT_FOUND: i32 = 4;

/// True when `branch` has the form Pile gives to a Thread's branch: below
/// `thread/`, with 8 or 12 hex digits of the Thread's id at its end.
pub fn is_thread_branch(branch: &str) -> bool {
    let Some(name) = branch.strip_prefix("thread/") else {
        return false;
    };
    let end = name.rsplit(['-', '/']).next().unwrap_or(name);
    matches!(end.len(), 8 | 12) && end.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Host and path of a git address, so one repository written as `https://`,
/// `ssh://` or `git@host:path` compares as equal. `None` for a local path.
/// Pile compares the addresses in a `pot.toml` by the same rule.
pub fn address(url: &str) -> Option<String> {
    let url = url.trim();
    let (host, path) = match url.split_once("://") {
        Some((scheme, rest)) if ["https", "http", "ssh", "git"].contains(&scheme) => {
            rest.split_once('/')?
        }
        Some(_) => return None,
        // A colon after a slash is part of a local path.
        None => url
            .split_once(':')
            .filter(|(host, _)| !host.contains('/'))?,
    };
    let host = host
        .rsplit_once('@')
        .map_or(host, |(_, host)| host)
        .to_ascii_lowercase();
    let host = host
        .strip_suffix(":443")
        .or_else(|| host.strip_suffix(":22"))
        .unwrap_or(&host);
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    (!host.is_empty() && !path.is_empty()).then(|| format!("{host}/{path}"))
}

/// A git address without a name or token in it, for output.
pub fn without_login(url: &str) -> String {
    match url.split_once("://") {
        Some((scheme, rest)) => {
            let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
            let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
            format!("{scheme}://{host}/{path}")
        }
        None => url.to_string(),
    }
}

/// The clone's `origin`, when it is another repository than the manifest names.
///
/// A repo that moves to another server changes its `url` in `pot.toml`, but a
/// clone keeps the address it was made from. Nothing fails then: `pull` goes
/// on reading the old server.
pub fn moved_origin(
    runner: &dyn Runner,
    git_bin: &str,
    clone: &Path,
    url: &str,
) -> Result<Option<String>> {
    let output = runner.run(&Cmd::new(git::origin_as_written_argv(git_bin, clone)))?;
    let origin = output.stdout.trim();
    if !output.success() || origin.is_empty() {
        return Ok(None);
    }
    Ok(match (address(origin), address(url)) {
        // Two spellings of a local path are not worth a warning.
        (Some(is), Some(should)) if is != should => Some(origin.to_string()),
        _ => None,
    })
}

/// The command that points a clone, and with it every worktree, at the
/// manifest's address.
pub fn set_origin_hint(git_bin: &str, clone: &Path, url: &str) -> String {
    let argv: Vec<String> = [
        git_bin,
        "-C",
        &clone.display().to_string(),
        "remote",
        "set-url",
        "origin",
        url,
    ]
    .map(str::to_string)
    .to_vec();
    exec::shell_join(&argv)
}

/// Where a new thread branch starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Start {
    /// The revision to create the branch from.
    pub from: String,
    /// The command that fetches it, when the server already has the branch.
    pub fetch: Option<Cmd>,
    /// Whether plain `git push` and `git pull` should use the server's branch
    /// of the same name.
    pub track: bool,
}

/// Where the thread branch starts in a clone that does not have it.
///
/// Somebody else, or an agent, may have pushed to a Pile Thread already, so
/// its branch starts from what the server has. A server that does not answer
/// stops the run: starting from the ref instead would leave out that work
/// without a word. Any other branch starts from `base`, without a network
/// call, as it always did.
pub fn start(
    runner: &dyn Runner,
    git_bin: &str,
    clone: &Path,
    branch: &str,
    base: &str,
) -> Result<Start> {
    let plain = |track| -> Result<Start> {
        Ok(Start {
            from: git::resolve_base(runner, git_bin, clone, base)?,
            fetch: None,
            track,
        })
    };
    if !is_thread_branch(branch)
        || !runner
            .run(&Cmd::new(git::origin_url_argv(git_bin, clone)))?
            .success()
    {
        return plain(false);
    }
    let ask = Cmd::new(git::remote_branch_argv(git_bin, clone, branch));
    let output = runner.run(&ask)?;
    if !output.success() {
        bail!(
            "`{}` exited {}, so pot cannot tell whether the Thread already has commits\n{}\n\
             hint: check the connection and your sign-in (`pile login <server>` for a repository on Pile)",
            ask.display(),
            output.status,
            output.stderr_tail(10)
        );
    }
    if output.stdout.trim().is_empty() {
        return plain(true);
    }
    Ok(Start {
        from: format!("refs/remotes/origin/{branch}"),
        fetch: Some(Cmd::new(git::fetch_branch_argv(git_bin, clone, branch))),
        track: true,
    })
}

/// Let plain `git push` and `git pull` use the server's branch, also before
/// the first push.
pub fn track(runner: &dyn Runner, git_bin: &str, clone: &Path, branch: &str) -> Result<()> {
    for cmd in git::track_argv(git_bin, clone, branch) {
        git::run_checked(runner, &Cmd::new(cmd))?;
    }
    Ok(())
}

fn pile(dir: &Path, args: &[&str]) -> Cmd {
    let mut argv = vec![exec::pile_bin()];
    argv.extend(args.iter().map(|arg| arg.to_string()));
    Cmd::new(argv).with_cwd(dir)
}

fn require_pile() -> Result<()> {
    exec::require(
        &exec::pile_bin(),
        "install Pile's command line `pile` and sign in with `pile login <server>`, or set POT_PILE",
    )
}

/// Ask in each checkout until one knows the Thread.
///
/// In a stack that moves one repo at a time, some checkouts belong to another
/// server. `pile` has nothing to go by there, or asks the wrong server, so
/// both answers only mean "try the next one". Every other failure, such as an
/// ended sign-in, is reported when no checkout knows the Thread.
fn ask_each(
    runner: &dyn Runner,
    dirs: &[PathBuf],
    name: &str,
    args: &[&str],
) -> Result<(PathBuf, Output)> {
    let mut said: Option<(bool, String)> = None;
    for dir in dirs {
        let output = runner.run(&pile(dir, args))?;
        if output.success() {
            return Ok((dir.clone(), output));
        }
        let next = matches!(output.status, WRONG_USE | NOT_FOUND);
        // The first real failure says more than a "not here" after it.
        if said.as_ref().is_none_or(|(other, _)| *other && !next) {
            said = Some((next, output.stderr_tail(5)));
        }
    }
    let said = said.map_or("no repo of it is checked out".to_string(), |(_, text)| text);
    bail!("no Pile Thread for {name}: {said}")
}

/// The branch the Pile Thread `name` has in the repos of a profile. `name` is
/// what `pile` takes: an id, the end of one, an address or a branch.
pub fn branch_of(
    m: &Manifest,
    profile: &str,
    name: &str,
    dry_run: bool,
    progress: &Progress,
    runner: &dyn Runner,
) -> Result<String> {
    require_pile()?;
    // `pile` learns the server from a clone's remote.
    clone::ensure_profile(m, profile, progress, runner, dry_run)?;
    let dirs: Vec<PathBuf> = m
        .profile(profile)?
        .repos
        .into_iter()
        .map(|repo| repo.clone)
        .filter(|clone| clone::is_git_checkout(clone))
        .collect();
    progress.info(format!("asking Pile for the Thread {name}"));
    let (_, output) = ask_each(
        runner,
        &dirs,
        name,
        &["thread", "show", "--json", "--", name],
    )?;
    let view = parse(&output)?;
    let mut branches: Vec<&str> = view["repos"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|repo| repo["branch"].as_str())
        .collect();
    branches.sort_unstable();
    branches.dedup();
    match branches.as_slice() {
        [one] => Ok(one.to_string()),
        [] => bail!(
            "the Pile Thread {name} has no repository, so it has no branch\n\
             hint: start one with code: `pile thread start \"…\" --project <profile> --all-repos`"
        ),
        many => bail!(
            "the Pile Thread {name} has different branches in its repositories ({}); \
             a pot thread has one\nhint: name one with --branch",
            many.join(", ")
        ),
    }
}

/// `pot open`: the page of the current or named thread's Pile Thread.
///
/// `pile` prints the address, and opens the browser when it has a terminal.
pub fn open(
    layout: &Layout,
    name: Option<&str>,
    progress: &Progress,
    runner: &dyn Runner,
    exe: &dyn Exec,
) -> Result<()> {
    let root = match name {
        Some(name) => layout.thread(name)?,
        None if layout.current().has_thread() => layout.current(),
        None => return Err(ConfigError::NoThreadHere.into()),
    };
    let (branch, dirs) = checkouts(layout, root, runner)?;
    let Some(branch) = branch else {
        bail!(
            "thread '{}' is on no branch of a Pile Thread\n\
             hint: a Pile Thread's branch is called thread/<title>-<id>; \
             `pot new <name> --profile <profile> --pile <Thread>` checks one out",
            root.name
        );
    };
    require_pile()?;
    let (dir, _) = ask_each(
        runner,
        &dirs,
        &branch,
        &["thread", "open", "--print", "--", &branch],
    )?;
    progress.finish();
    exe.exec(&pile(&dir, &["thread", "open", "--", &branch]))
}

/// The Pile branch of a thread and the worktrees that are on it.
fn checkouts(
    layout: &Layout,
    root: &Root,
    runner: &dyn Runner,
) -> Result<(Option<String>, Vec<PathBuf>)> {
    let m = thread::manifest(layout, root)?;
    let git_bin = exec::git_bin();
    let mut found: Option<String> = None;
    let mut dirs = Vec::new();
    for entry in m.repos.values() {
        let path = root.path.join(&entry.clone_rel);
        if !clone::is_git_checkout(&path) {
            continue;
        }
        let output = runner.run(&Cmd::new(git::current_branch_argv(&git_bin, &path)))?;
        let branch = output.stdout.trim();
        if !output.success() || !is_thread_branch(branch) {
            continue;
        }
        if found.as_deref().is_none_or(|one| one == branch) {
            found = Some(branch.to_string());
            dirs.push(path);
        }
    }
    Ok((found, dirs))
}

/// What a Pile Thread says about a local thread.
pub struct Landing {
    /// For the rows of repos that are on that server; `None` for the others.
    pub rows: Vec<Option<Value>>,
    /// For people: title, state, address, and what stands in the way.
    pub text: String,
}

/// Ask Pile about the Thread that `rows`, one local thread's repos, are on.
/// `None` when no repo is on a Pile Thread's branch.
pub fn landing(rows: &[Row], progress: &Progress, runner: &dyn Runner) -> Result<Option<Landing>> {
    let Some(branch) = rows
        .iter()
        .map(|row| row.branch.as_str())
        .find(|branch| is_thread_branch(branch))
    else {
        return Ok(None);
    };
    require_pile()?;
    let dirs: Vec<PathBuf> = rows
        .iter()
        .filter(|row| row.branch == branch)
        .map(|row| PathBuf::from(&row.path))
        .collect();
    progress.info(format!("asking Pile about {branch}"));
    let (dir, output) = ask_each(
        runner,
        &dirs,
        branch,
        &["thread", "open", "--print", "--", branch],
    )?;
    let page = output.stdout.trim().to_string();
    let run = |args: &[&str]| git::run_checked(runner, &pile(&dir, args));

    let view = parse(&run(&["thread", "show", "--json", "--", branch])?)?;
    let state = parse(&run(&[
        "thread", "land", "--status", "--json", "--", branch,
    ])?)?;
    let words = run(&["thread", "land", "--status", "--", branch])?.stdout;
    let repos = parse(&run(&["repo", "list", "--json"])?)?;

    // `<server>/<organisation>/threads/<id>`: a repository's git address has
    // the same beginning.
    let start = page.split_once("/threads/").map_or("", |(start, _)| start);
    let git_bin = exec::git_bin();
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let output = runner.run(&Cmd::new(git::origin_as_written_argv(
            &git_bin,
            Path::new(&row.path),
        )))?;
        let here = address(&output.stdout);
        let repo = repos.as_array().into_iter().flatten().find(|repo| {
            let path = repo["path"].as_str().unwrap_or_default();
            here.is_some() && address(&format!("{start}/{path}")) == here
        });
        out.push(match repo {
            Some(repo) if row.branch == branch => {
                let own = view["repos"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|own| own["repo"] == repo["id"]);
                Some(json!({
                    "thread": view["id"],
                    "page": page,
                    "title": view["title"],
                    "state": view["state"],
                    // `null` until the repo has a pushed commit in the Thread.
                    "pushed": own.map_or(Value::Null, |own| own["head"].clone()),
                    "landed": own.map_or(Value::Null, |own| own["landed"].clone()),
                    "landing": state,
                }))
            }
            _ => None,
        });
    }

    let mut text = format!(
        "{} ({})\n  {page}\n",
        plain(view["title"].as_str().unwrap_or("untitled")),
        view["state"].as_str().unwrap_or("unknown")
    );
    let (landed, open) = landed(&view, &repos);
    if !landed.is_empty() {
        text.push_str(&format!("  Landed: {}.\n", landed.join(", ")));
    }
    // A Thread settles when it has landed, and Pile then says that a settled
    // Thread cannot land. True, and wrong to read when nothing is left to land.
    if landed.is_empty() || open {
        for line in words.lines() {
            text.push_str(&format!("  {line}\n"));
        }
    }
    Ok(Some(Landing { rows: out, text }))
}

/// The Thread's repositories that landed, each with its commit, and whether
/// pushed work in another one is still to land. A new push to a landed one
/// makes Pile forget that it landed.
fn landed(view: &Value, repos: &Value) -> (Vec<String>, bool) {
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let all = list(repos);
    let mut landed = Vec::new();
    let mut open = false;
    for own in list(&view["repos"]) {
        let Some(commit) = own["landed"].as_str() else {
            open |= own["head"].is_string();
            continue;
        };
        let path = all
            .iter()
            .find(|repo| repo["id"] == own["repo"])
            .and_then(|repo| repo["path"].as_str())
            .unwrap_or("a repository you may not see");
        let short: String = commit.chars().take(8).collect();
        landed.push(format!("{} as {}", plain(path), plain(&short)));
    }
    (landed, open)
}

fn parse(output: &Output) -> Result<Value> {
    serde_json::from_str(&output.stdout)
        .context("cannot read what `pile` said; pot and `pile` may be of different ages")
}

/// Somebody else wrote the title, so it must not drive this terminal.
fn plain(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_form_pile_gives_is_a_threads_branch() {
        for branch in [
            "thread/basket-1f0c33a2",
            "thread/1f0c33a2",
            "thread/a/b-1f0c33a21f0c",
        ] {
            assert!(is_thread_branch(branch), "{branch}");
        }
        for branch in [
            "stack/basket",
            "thread/basket",
            "thread/basket-1f0c33",
            "thread/basket-1f0c33zz",
            "basket-1f0c33a2",
        ] {
            assert!(!is_thread_branch(branch), "{branch}");
        }
    }

    #[test]
    fn one_repository_has_many_spellings() {
        let shop = Some("pile.test/acme/tools/shop".to_string());
        for url in [
            "https://pile.test/acme/tools/shop.git",
            "https://me:token@PILE.test:443/acme/tools/shop",
            "ssh://git@pile.test:22/acme/tools/shop.git/",
            "git@pile.test:acme/tools/shop.git\n",
        ] {
            assert_eq!(address(url), shop, "{url}");
        }
        assert_ne!(address("https://gitlab.test/acme/tools/shop.git"), shop);
        assert_eq!(
            address("http://127.0.0.1:7970/acme/shop.git").as_deref(),
            Some("127.0.0.1:7970/acme/shop")
        );
        for local in ["/srv/git/shop.git", "../a:b/shop", "file:///srv/shop.git"] {
            assert_eq!(address(local), None, "{local}");
        }
    }

    #[test]
    fn a_thread_has_landed_when_no_pushed_work_is_left() {
        let repos = json!([{"id": "r1", "path": "tools/rig"}, {"id": "r2", "path": "ui"}]);
        let view = |ui: Value| {
            json!({"repos": [
                {"repo": "r1", "head": "aaaaaaaaaaaa", "landed": "0123456789ab"},
                ui,
                // Chosen for the Thread, but nobody pushed there.
                {"repo": "r3", "head": null, "landed": null},
            ]})
        };
        let rig = "tools/rig as 01234567".to_string();
        assert_eq!(
            landed(
                &view(json!({"repo": "r2", "head": "b", "landed": "fedcba98"})),
                &repos
            ),
            (vec![rig.clone(), "ui as fedcba98".to_string()], false)
        );
        assert_eq!(
            landed(
                &view(json!({"repo": "r2", "head": "b", "landed": null})),
                &repos
            ),
            (vec![rig], true)
        );
    }

    #[test]
    fn a_token_in_an_address_is_not_shown() {
        assert_eq!(
            without_login("https://me:secret@pile.test/acme/shop.git"),
            "https://pile.test/acme/shop.git"
        );
        assert_eq!(
            without_login("git@pile.test:acme/shop.git"),
            "git@pile.test:acme/shop.git"
        );
    }
}
