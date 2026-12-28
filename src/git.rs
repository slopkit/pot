//! Thread worktrees through the git executable: create, inspect, remove.
//!
//! The argv builders and parsers here are pure. The functions that take a
//! `Runner` run one git command each and return parsed results, so callers
//! decide what a failure means.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use crate::exec::{Cmd, Output, Runner};

/// The oldest git pot supports: `merge-tree --write-tree` arrived in 2.38.
pub const MIN_GIT: (u32, u32) = (2, 38);

/// The hint for a git that is too old for a command pot runs.
pub fn min_git_hint() -> String {
    format!(
        "pot needs git {}.{} or newer; upgrade git and run `pot doctor`",
        MIN_GIT.0, MIN_GIT.1
    )
}

fn git_c(git: &str, dir: &Path) -> Vec<String> {
    vec![git.to_string(), "-C".to_string(), dir.display().to_string()]
}

fn argv(git: &str, dir: &Path, rest: &[&str]) -> Vec<String> {
    let mut argv = git_c(git, dir);
    argv.extend(rest.iter().map(|arg| arg.to_string()));
    argv
}

/// `git -C <clone> worktree list --porcelain -z`
pub fn worktree_list_argv(git: &str, clone: &Path) -> Vec<String> {
    argv(git, clone, &["worktree", "list", "--porcelain", "-z"])
}

/// `git -C <clone> show-ref --verify --quiet refs/heads/<branch>`
///
/// Exit 0 when the local branch exists, 1 when it does not.
pub fn branch_exists_argv(git: &str, clone: &Path, branch: &str) -> Vec<String> {
    argv(
        git,
        clone,
        &[
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ],
    )
}

/// `git -C <clone> show-ref --verify --quiet <full ref>` for any full ref name.
pub fn ref_exists_argv(git: &str, clone: &Path, full_ref: &str) -> Vec<String> {
    argv(git, clone, &["show-ref", "--verify", "--quiet", full_ref])
}

/// `git -C <path> merge-base --is-ancestor <commit> <of>`
///
/// Exit 0 when `commit` is reachable from `of`, 1 when it is not.
pub fn is_ancestor_argv(git: &str, path: &Path, commit: &str, of: &str) -> Vec<String> {
    argv(git, path, &["merge-base", "--is-ancestor", commit, of])
}

/// `git -C <clone> worktree add -b <branch> <path> <base>` for a new branch,
/// or `git -C <clone> worktree add <path> <branch>` for an existing one.
pub fn worktree_add_argv(
    git: &str,
    clone: &Path,
    path: &Path,
    branch: &str,
    base: &str,
    create: bool,
) -> Vec<String> {
    let path = path.display().to_string();
    if create {
        argv(git, clone, &["worktree", "add", "-b", branch, &path, base])
    } else {
        argv(git, clone, &["worktree", "add", &path, branch])
    }
}

/// `git -C <clone> worktree remove --force <path>`
///
/// One `--force` discards local changes and untracked files; a locked
/// `git -C <clone> switch <branch>`, or `switch -c <branch> <base>` to create
/// it: the primary checkout's thread works in the canonical clone itself.
pub fn switch_argv(
    git: &str,
    clone: &Path,
    branch: &str,
    create_from: Option<&str>,
) -> Vec<String> {
    match create_from {
        Some(base) => argv(git, clone, &["switch", "-c", branch, base]),
        None => argv(git, clone, &["switch", branch]),
    }
}

/// `git -C <clone> remote get-url origin`: exit 0 when the clone has an origin.
pub fn origin_url_argv(git: &str, clone: &Path) -> Vec<String> {
    argv(git, clone, &["remote", "get-url", "origin"])
}

/// `git -C <clone> config --get remote.origin.url`: the address as it was
/// written. `remote get-url` answers with the user's `insteadOf` rewrites
/// applied, which says how git connects and not which repository is meant.
pub fn origin_as_written_argv(git: &str, clone: &Path) -> Vec<String> {
    argv(git, clone, &["config", "--get", "remote.origin.url"])
}

/// `git -C <clone> fetch --quiet origin <ref>`: refresh `origin/<ref>` only.
pub fn fetch_origin_argv(git: &str, clone: &Path, reference: &str) -> Vec<String> {
    argv(git, clone, &["fetch", "--quiet", "origin", reference])
}

/// `git -C <clone> ls-remote --heads origin refs/heads/<branch>`: empty output
/// when the server does not have the branch, a failure when it cannot be asked.
pub fn remote_branch_argv(git: &str, clone: &Path, branch: &str) -> Vec<String> {
    argv(
        git,
        clone,
        &[
            "ls-remote",
            "--heads",
            "origin",
            &format!("refs/heads/{branch}"),
        ],
    )
}

/// `git -C <clone> fetch --quiet origin
/// +refs/heads/<branch>:refs/remotes/origin/<branch>`
pub fn fetch_branch_argv(git: &str, clone: &Path, branch: &str) -> Vec<String> {
    argv(
        git,
        clone,
        &[
            "fetch",
            "--quiet",
            "origin",
            &format!("+refs/heads/{branch}:refs/remotes/origin/{branch}"),
        ],
    )
}

/// `git -C <clone> config branch.<branch>.remote origin`, and `.merge` with
/// the branch of the same name. `branch --set-upstream-to` refuses a branch
/// the server does not have yet.
pub fn track_argv(git: &str, clone: &Path, branch: &str) -> [Vec<String>; 2] {
    let set = |key: &str, value: &str| {
        argv(
            git,
            clone,
            &["config", &format!("branch.{branch}.{key}"), value],
        )
    };
    [
        set("remote", "origin"),
        set("merge", &format!("refs/heads/{branch}")),
    ]
}

/// `git -C <worktree> symbolic-ref --quiet --short HEAD`: the branch, or
/// exit 1 on a detached HEAD.
pub fn current_branch_argv(git: &str, worktree: &Path) -> Vec<String> {
    argv(
        git,
        worktree,
        &["symbolic-ref", "--quiet", "--short", "HEAD"],
    )
}

/// `git -C <worktree> worktree move <from> <to>`
pub fn worktree_move_argv(git: &str, clone: &Path, from: &Path, to: &Path) -> Vec<String> {
    let mut argv = argv(git, clone, &["worktree", "move"]);
    argv.push(from.display().to_string());
    argv.push(to.display().to_string());
    argv
}

/// `git -C <clone> worktree repair <worktree>…`
pub fn worktree_repair_argv(git: &str, clone: &Path, worktrees: &[PathBuf]) -> Vec<String> {
    let mut argv = argv(git, clone, &["worktree", "repair"]);
    argv.extend(worktrees.iter().map(|path| path.display().to_string()));
    argv
}

/// `git -C <clone> fetch . origin/<ref>:<ref>`: fast-forward a local branch
/// that is not checked out to its fetched origin, without touching any work
/// tree. git refuses a non-fast-forward and a branch checked out anywhere.
pub fn fast_forward_ref_argv(git: &str, clone: &Path, reference: &str) -> Vec<String> {
    argv(
        git,
        clone,
        &["fetch", ".", &format!("origin/{reference}:{reference}")],
    )
}

/// worktree still refuses, which is the user's lock to lift.
pub fn worktree_remove_argv(git: &str, clone: &Path, path: &Path) -> Vec<String> {
    argv(
        git,
        clone,
        &["worktree", "remove", "--force", &path.display().to_string()],
    )
}

/// `git -C <clone> worktree prune`: forget worktrees whose directory is gone.
pub fn worktree_prune_argv(git: &str, clone: &Path) -> Vec<String> {
    argv(git, clone, &["worktree", "prune"])
}

/// `git -C <clone> branch -D -- <branch>`
pub fn branch_delete_argv(git: &str, clone: &Path, branch: &str) -> Vec<String> {
    argv(git, clone, &["branch", "-D", "--", branch])
}

/// `git -C <worktree> status --porcelain=v2 -z --untracked-files=normal
/// --ignore-submodules=none`
pub fn status_argv(git: &str, worktree: &Path) -> Vec<String> {
    argv(
        git,
        worktree,
        &[
            "status",
            "--porcelain=v2",
            "-z",
            "--untracked-files=normal",
            "--ignore-submodules=none",
        ],
    )
}

/// `status_argv` limited to the stack's own files: the thread's repo
/// worktrees and its `.pot` project live inside a thread root but are not part
/// of the stack repo, so they are excluded by pathspec.
pub fn status_excluding_argv(git: &str, worktree: &Path, excludes: &[PathBuf]) -> Vec<String> {
    let mut argv = status_argv(git, worktree);
    argv.push("--".to_string());
    argv.push(".".to_string());
    for path in excludes {
        argv.push(format!(":(exclude){}", path.display()));
    }
    argv
}

/// Local changes in the stack's own files of a checkout.
pub fn stack_changes(
    runner: &dyn Runner,
    git: &str,
    worktree: &Path,
    excludes: &[PathBuf],
) -> Result<Changes> {
    let output = run_checked(
        runner,
        &Cmd::new(status_excluding_argv(git, worktree, excludes)),
    )?;
    Ok(parse_status(&output.stdout))
}

/// `git -C <clone> rev-list --count <range>`
pub fn count_argv(git: &str, clone: &Path, range: &str) -> Vec<String> {
    argv(git, clone, &["rev-list", "--count", range])
}

/// `git -C <clone> rev-list --reverse --first-parent <range>`: oldest first.
pub fn first_parent_argv(git: &str, clone: &Path, range: &str) -> Vec<String> {
    argv(
        git,
        clone,
        &["rev-list", "--reverse", "--first-parent", range],
    )
}

/// `git -C <clone> rev-parse --verify <rev>^{tree}`
pub fn tree_argv(git: &str, clone: &Path, rev: &str) -> Vec<String> {
    argv(
        git,
        clone,
        &["rev-parse", "--verify", &format!("{rev}^{{tree}}")],
    )
}

/// `git -C <clone> merge-tree --write-tree <base> <commit>`
///
/// Exit 0 prints the merged tree; exit 1 means the merge conflicts.
pub fn merge_tree_argv(git: &str, clone: &Path, base: &str, commit: &str) -> Vec<String> {
    argv(git, clone, &["merge-tree", "--write-tree", base, commit])
}

/// `git -C <dir> ls-files -z -o -i --exclude-standard --directory`: ignored
/// files, and directories git ignores as a whole (with a trailing `/`).
pub fn ignored_argv(git: &str, dir: &Path) -> Vec<String> {
    argv(
        git,
        dir,
        &[
            "ls-files",
            "-z",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
        ],
    )
}

/// One entry of `git worktree list --porcelain -z`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeEntry {
    pub path: PathBuf,
    pub head: Option<String>,
    /// The short branch name, without `refs/heads/`.
    pub branch: Option<String>,
    pub detached: bool,
    pub bare: bool,
    pub prunable: bool,
}

/// Parse `git worktree list --porcelain -z`: NUL-terminated attribute lines,
/// with an empty field between worktrees.
pub fn parse_worktree_list(stdout: &str) -> Vec<WorktreeEntry> {
    let mut entries = Vec::new();
    let mut current: Option<WorktreeEntry> = None;
    for field in stdout.split('\0') {
        if field.is_empty() {
            if let Some(entry) = current.take() {
                entries.push(entry);
            }
            continue;
        }
        let (key, value) = match field.split_once(' ') {
            Some((key, value)) => (key, Some(value)),
            None => (field, None),
        };
        if key == "worktree" {
            if let Some(entry) = current.take() {
                entries.push(entry);
            }
            current = Some(WorktreeEntry {
                path: PathBuf::from(value.unwrap_or_default()),
                head: None,
                branch: None,
                detached: false,
                bare: false,
                prunable: false,
            });
            continue;
        }
        let Some(entry) = current.as_mut() else {
            continue;
        };
        match key {
            "HEAD" => entry.head = value.map(str::to_string),
            "branch" => {
                entry.branch =
                    value.map(|name| name.strip_prefix("refs/heads/").unwrap_or(name).to_string())
            }
            "detached" => entry.detached = true,
            "bare" => entry.bare = true,
            "prunable" => entry.prunable = true,
            _ => {}
        }
    }
    if let Some(entry) = current {
        entries.push(entry);
    }
    entries
}

/// Local changes in one worktree, from `git status --porcelain=v2 -z`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Changes {
    pub staged: bool,
    pub modified: bool,
    pub untracked: bool,
    pub renamed: bool,
    pub deleted: bool,
    pub conflicted: bool,
    /// A submodule with a new commit, modified content, or untracked files.
    pub submodule: bool,
}

impl Changes {
    /// The glossary's Dirty: any local change. Ignored files never appear in
    /// the porcelain output pot asks for.
    pub fn dirty(&self) -> bool {
        self.staged
            || self.modified
            || self.untracked
            || self.renamed
            || self.deleted
            || self.conflicted
            || self.submodule
    }
}

/// Parse `git status --porcelain=v2 -z` (no `--branch`, so no headers).
///
/// Ordinary entries are `1 <XY> <sub> …`, renames and copies are `2 <XY> <sub>
/// … <path>` followed by one more NUL field (the original path), unmerged
/// entries are `u …`, and untracked ones are `? <path>`.
pub fn parse_status(stdout: &str) -> Changes {
    let mut changes = Changes::default();
    let mut fields = stdout.split('\0');
    while let Some(field) = fields.next() {
        let mut parts = field.splitn(4, ' ');
        let kind = parts.next().unwrap_or_default();
        match kind {
            "1" | "2" => {
                let xy = parts.next().unwrap_or("..");
                let sub = parts.next().unwrap_or("N...");
                let mut chars = xy.chars();
                let x = chars.next().unwrap_or('.');
                let y = chars.next().unwrap_or('.');
                if x != '.' {
                    changes.staged = true;
                }
                if y == 'M' || y == 'T' {
                    changes.modified = true;
                }
                if x == 'D' || y == 'D' {
                    changes.deleted = true;
                }
                if kind == "2" {
                    changes.renamed = true;
                    // The original path is its own NUL-terminated field.
                    fields.next();
                }
                if sub.starts_with('S') && sub != "S..." {
                    changes.submodule = true;
                }
            }
            "u" => changes.conflicted = true,
            "?" => changes.untracked = true,
            _ => {}
        }
    }
    changes
}

/// Parse the NUL-separated `ls-files --directory` output into relative paths
/// and whether each is a directory (git prints those with a trailing `/`).
pub fn parse_ignored(stdout: &str) -> Vec<(PathBuf, bool)> {
    stdout
        .split('\0')
        .filter(|entry| !entry.is_empty())
        .map(|entry| match entry.strip_suffix('/') {
            Some(dir) => (PathBuf::from(dir), true),
            None => (PathBuf::from(entry), false),
        })
        .collect()
}

/// The newest index in `0..len` for which `merged(index)` holds, given that
/// index 0 holds and index `len - 1` does not.
///
/// A binary search: it assumes the merged commits form a prefix of the
/// first-parent history, which is what a squash merge of early work looks
/// like. When history is not monotone (a revert on the ref), the answer is
/// still an index whose commit is merged, so the caller's count stays between
/// 1 and the full branch length.
pub fn merged_prefix(len: usize, mut merged: impl FnMut(usize) -> Result<bool>) -> Result<usize> {
    debug_assert!(len >= 2);
    let (mut lo, mut hi) = (0usize, len - 1);
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        if merged(mid)? {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Ok(lo)
}

/// Compare a path git reports with a path pot planned, resolving symlinks on
/// both sides when they exist.
pub fn same_path(reported: &Path, planned: &Path) -> bool {
    match (fs::canonicalize(reported), fs::canonicalize(planned)) {
        (Ok(a), Ok(b)) => a == b,
        _ => reported == planned,
    }
}

/// Run a command and fail with its stderr tail unless it exits 0.
pub fn run_checked(runner: &dyn Runner, cmd: &Cmd) -> Result<Output> {
    let output = runner.run(cmd)?;
    if !output.success() {
        bail!(
            "`{}` exited {}\n{}",
            cmd.display(),
            output.status,
            output.stderr_tail(20)
        );
    }
    Ok(output)
}

/// Every worktree registered with the clone.
pub fn worktrees(runner: &dyn Runner, git: &str, clone: &Path) -> Result<Vec<WorktreeEntry>> {
    let cmd = Cmd::new(worktree_list_argv(git, clone));
    let output = run_checked(runner, &cmd)?;
    Ok(parse_worktree_list(&output.stdout))
}

/// The registered worktree at `path`, if any.
pub fn worktree_at<'a>(entries: &'a [WorktreeEntry], path: &Path) -> Option<&'a WorktreeEntry> {
    entries.iter().find(|entry| same_path(&entry.path, path))
}

/// True when the local branch exists.
pub fn branch_exists(runner: &dyn Runner, git: &str, clone: &Path, branch: &str) -> Result<bool> {
    exists(runner, &Cmd::new(branch_exists_argv(git, clone, branch)))
}

/// True when the full ref exists.
pub fn ref_exists(runner: &dyn Runner, git: &str, clone: &Path, full_ref: &str) -> Result<bool> {
    exists(runner, &Cmd::new(ref_exists_argv(git, clone, full_ref)))
}

/// True when `commit` is reachable from `of`. Both must name commits.
pub fn is_ancestor(
    runner: &dyn Runner,
    git: &str,
    path: &Path,
    commit: &str,
    of: &str,
) -> Result<bool> {
    exists(runner, &Cmd::new(is_ancestor_argv(git, path, commit, of)))
}

fn exists(runner: &dyn Runner, cmd: &Cmd) -> Result<bool> {
    let output = runner.run(cmd)?;
    match output.status {
        0 => Ok(true),
        1 => Ok(false),
        status => bail!(
            "`{}` exited {status}\n{}",
            cmd.display(),
            output.stderr_tail(20)
        ),
    }
}

/// The revision to branch from or measure against for a manifest ref: the
/// local branch when the clone has it, else `origin/<ref>` when only the
/// remote-tracking branch exists, else the name unchanged for git to resolve
/// (a tag, a commit, or an error git explains).
pub fn resolve_base(runner: &dyn Runner, git: &str, clone: &Path, name: &str) -> Result<String> {
    if exists(
        runner,
        &Cmd::new(ref_exists_argv(git, clone, &format!("refs/heads/{name}"))),
    )? {
        return Ok(format!("refs/heads/{name}"));
    }
    if exists(
        runner,
        &Cmd::new(ref_exists_argv(
            git,
            clone,
            &format!("refs/remotes/origin/{name}"),
        )),
    )? {
        return Ok(format!("refs/remotes/origin/{name}"));
    }
    Ok(name.to_string())
}

/// Local changes in a worktree.
pub fn changes(runner: &dyn Runner, git: &str, worktree: &Path) -> Result<Changes> {
    let output = run_checked(runner, &Cmd::new(status_argv(git, worktree)))?;
    Ok(parse_status(&output.stdout))
}

fn count(runner: &dyn Runner, git: &str, clone: &Path, range: &str) -> Result<i64> {
    let output = run_checked(runner, &Cmd::new(count_argv(git, clone, range)))?;
    output
        .stdout
        .trim()
        .parse()
        .with_context(|| format!("cannot read a commit count from `{}`", output.stdout.trim()))
}

/// Commits on `base` that `head` does not have.
pub fn behind(runner: &dyn Runner, git: &str, clone: &Path, base: &str, head: &str) -> Result<i64> {
    count(runner, git, clone, &format!("{head}..{base}"))
}

/// The glossary's Ahead: commits on `head` whose work is not yet on `base`.
///
/// Zero when nothing is ahead or when merging `head` into `base` would change
/// nothing (a squash merge of the whole branch). Otherwise the commits after
/// the newest first-parent commit that is already merged, or every commit when
/// even the oldest is not.
pub fn ahead(runner: &dyn Runner, git: &str, clone: &Path, base: &str, head: &str) -> Result<i64> {
    let n = count(runner, git, clone, &format!("{base}..{head}"))?;
    if n == 0 {
        return Ok(0);
    }
    let tree = run_checked(runner, &Cmd::new(tree_argv(git, clone, base)))?
        .stdout
        .trim()
        .to_string();
    let merged =
        |commit: &str| -> Result<bool> { adds_nothing(runner, git, clone, base, &tree, commit) };

    if merged(head)? {
        return Ok(0);
    }
    let output = run_checked(
        runner,
        &Cmd::new(first_parent_argv(git, clone, &format!("{base}..{head}"))),
    )?;
    let commits: Vec<&str> = output.stdout.split_whitespace().collect();
    if commits.len() < 2 || !merged(commits[0])? {
        return Ok(n);
    }
    let newest = merged_prefix(commits.len(), |index| merged(commits[index]))?;
    count(runner, git, clone, &format!("{}..{head}", commits[newest]))
}

/// True when merging `commit` into `base` (whose tree is `base_tree`) yields
/// exactly `base_tree`: the commit's work is already there.
fn adds_nothing(
    runner: &dyn Runner,
    git: &str,
    clone: &Path,
    base: &str,
    base_tree: &str,
    commit: &str,
) -> Result<bool> {
    let cmd = Cmd::new(merge_tree_argv(git, clone, base, commit));
    let output = runner.run(&cmd)?;
    match output.status {
        0 => Ok(output.stdout.lines().next().map(str::trim) == Some(base_tree)),
        1 => Ok(false),
        status => bail!(
            "`{}` exited {status}\n{}\nhint: {}",
            cmd.display(),
            output.stderr_tail(10),
            min_git_hint()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worktree_list_reads_branches_detached_and_prunable_entries() {
        let stdout = "worktree /s/repos/a\0HEAD 1111\0branch refs/heads/main\0\0\
                      worktree /s/threads/t/a\0HEAD 2222\0branch refs/heads/stack/t\0\0\
                      worktree /s/threads/d/a\0HEAD 3333\0detached\0\0\
                      worktree /s/threads/gone/a\0HEAD 4444\0branch refs/heads/stack/gone\0prunable gitdir file points to non-existent location\0\0";
        let entries = parse_worktree_list(stdout);
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[1].path, PathBuf::from("/s/threads/t/a"));
        assert_eq!(entries[1].branch.as_deref(), Some("stack/t"));
        assert_eq!(entries[1].head.as_deref(), Some("2222"));
        assert!(entries[2].detached && entries[2].branch.is_none());
        assert!(entries[3].prunable);
        assert!(!entries[0].prunable && !entries[0].detached);
    }

    #[test]
    fn worktree_list_keeps_paths_with_spaces() {
        let entries =
            parse_worktree_list("worktree /s/my threads/a\0HEAD 1\0branch refs/heads/x\0\0");
        assert_eq!(entries[0].path, PathBuf::from("/s/my threads/a"));
    }

    #[test]
    fn empty_status_is_clean() {
        assert!(!parse_status("").dirty());
    }

    #[test]
    fn status_flags_each_kind_of_change() {
        let modified = parse_status("1 .M N... 100644 100644 100644 aaa aaa file.txt\0");
        assert!(modified.modified && !modified.staged && modified.dirty());

        let staged = parse_status("1 A. N... 000000 100644 100644 000 aaa new.txt\0");
        assert!(staged.staged && !staged.modified);

        let deleted = parse_status("1 .D N... 100644 100644 000000 aaa aaa gone.txt\0");
        assert!(deleted.deleted);

        let renamed = parse_status(
            "2 R. N... 100644 100644 100644 aaa aaa R100 new.txt\0old.txt\0? extra.txt\0",
        );
        assert!(renamed.renamed && renamed.staged);
        assert!(
            renamed.untracked,
            "the field after a rename's origin is still read"
        );

        let conflicted = parse_status("u UU N... 100644 100644 100644 100644 a b c both.txt\0");
        assert!(conflicted.conflicted && conflicted.dirty());

        let untracked = parse_status("? notes.txt\0");
        assert!(untracked.untracked && !untracked.modified);
    }

    #[test]
    fn a_submodule_with_changes_is_dirty() {
        let changed = parse_status("1 .M S.M. 160000 160000 160000 aaa aaa vendor/lib\0");
        assert!(changed.submodule && changed.dirty());

        let new_commit = parse_status("1 .M SC.. 160000 160000 160000 aaa aaa vendor/lib\0");
        assert!(new_commit.submodule);
    }

    #[test]
    fn ignored_entries_mark_directories() {
        let entries = parse_ignored(".env\0node_modules/\0target/\0");
        assert_eq!(
            entries,
            vec![
                (PathBuf::from(".env"), false),
                (PathBuf::from("node_modules"), true),
                (PathBuf::from("target"), true),
            ]
        );
    }

    fn search(merged: &[bool]) -> usize {
        merged_prefix(merged.len(), |index| Ok(merged[index])).expect("search")
    }

    #[test]
    fn merged_prefix_finds_the_newest_merged_commit() {
        assert_eq!(search(&[true, false]), 0);
        assert_eq!(search(&[true, true, false]), 1);
        assert_eq!(search(&[true, true, true, true, false, false, false]), 3);
        assert_eq!(search(&[true, false, false, false, false, false]), 0);
    }

    #[test]
    fn merged_prefix_over_a_non_monotone_history_still_lands_on_a_merged_commit() {
        let merged = [true, false, true, false, false];
        let index = search(&merged);
        assert!(merged[index], "landed on {index}");
        assert!(index < merged.len() - 1);
    }
}
