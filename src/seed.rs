//! Seeding: copy one repo's gitignored files from a seed thread's worktree
//! into a new thread's worktree, so dependencies and caches arrive warm.
//!
//! Selection starts from what git ignores in the source (`ls-files --ignored
//! --directory`). A `.worktreeinclude` in the source narrows it: gitignore
//! syntax, a match means "copy", and a folder git ignores as a whole is
//! entered only when a line names a literal path inside it. The profile's
//! `copy_exclude`, other VCS folders, and worktrees nested in the source are
//! always left out.
//!
//! The copy never overwrites: an entry that already exists in the destination
//! is kept. Symlinks are recreated as symlinks, nothing is written through a
//! symlinked directory in the destination, regular files keep their source
//! modification time (build tools compare them), and files are cloned with
//! reflink where the filesystem supports it.

use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

use anyhow::{bail, Context, Result};
use ignore::gitignore::{Gitignore, GitignoreBuilder};

/// Folders of other version-control tools and of worktree tools: state tied
/// to one working directory, never shared. Matched by name at any depth.
pub const BUILTIN_EXCLUDES: &[&str] = &[
    ".bzr",
    ".conductor",
    ".entire",
    ".hg",
    ".jj",
    ".pijul",
    ".sl",
    ".svn",
    ".worktrees",
];

/// How many threads copy files at once.
const COPY_THREADS: usize = 4;

/// The parsed `.worktreeinclude` of a source worktree.
pub struct Include {
    matcher: Gitignore,
    /// For every non-negated line that names a path below the root: its
    /// literal leading components, and whether the line goes deeper.
    literal_paths: Vec<(Vec<String>, bool)>,
}

impl Include {
    /// Parse the file's text. `root` is the source worktree.
    pub fn parse(root: &Path, text: &str) -> Result<Include> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut builder = GitignoreBuilder::new(root);
        let mut literal_paths = Vec::new();
        for (index, line) in text.lines().enumerate() {
            builder
                .add_line(None, line)
                .with_context(|| format!(".worktreeinclude line {}: {line:?}", index + 1))?;
            if let Some(components) = literal_path(line) {
                literal_paths.push(components);
            }
        }
        let matcher = builder
            .build()
            .context("cannot build the .worktreeinclude matcher")?;
        Ok(Include {
            matcher,
            literal_paths,
        })
    }

    /// True when a line selects `rel` (or a folder above it) for copying.
    pub fn selects(&self, rel: &Path, is_dir: bool) -> bool {
        self.matcher
            .matched_path_or_any_parents(rel, is_dir)
            .is_ignore()
    }

    /// True when some line can match a path strictly inside the folder `rel`,
    /// so the folder must be entered to find it.
    pub fn reaches_inside(&self, rel: &Path) -> bool {
        let dir: Vec<String> = rel
            .components()
            .filter_map(|c| match c {
                Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
                _ => None,
            })
            .collect();
        // A line reaches inside `dir` when it names a longer literal path that
        // starts with `dir`, or when `dir` sits below the line's literal
        // prefix and a wildcard follows (`vendor/*/lib` reaches `vendor/x`).
        self.literal_paths.iter().any(|(literal, deeper)| {
            let common = literal.len().min(dir.len());
            literal[..common] == dir[..common] && (literal.len() > dir.len() || *deeper)
        })
    }
}

/// The literal leading components of a line that names a path below the
/// root, and whether the line goes deeper than them (a wildcard component
/// follows). `None` for comments, negations, blank lines, unanchored patterns
/// (no `/` except a trailing one, so they match at any depth), and lines that
/// start with a wildcard (`**/x`, `*/cache`), which name no folder.
fn literal_path(line: &str) -> Option<(Vec<String>, bool)> {
    let line = line.trim_end();
    if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
        return None;
    }
    let body = line.strip_suffix('/').unwrap_or(line);
    if !(body.starts_with('/') || body.contains('/')) {
        return None;
    }
    let parts: Vec<&str> = body
        .trim_start_matches('/')
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    let literal: Vec<String> = parts
        .iter()
        .take_while(|part| !part.contains(['*', '?', '[', '\\']))
        .map(|part| part.to_string())
        .collect();
    if literal.is_empty() {
        return None;
    }
    let deeper = literal.len() < parts.len();
    Some((literal, deeper))
}

/// What decides whether an entry is copied.
pub struct Filter {
    include: Option<Include>,
    exclude: Option<Gitignore>,
    /// Other worktrees, relative to the source, that live inside it.
    nested: Vec<PathBuf>,
}

impl Filter {
    /// `source` is the seed worktree; `worktrees` every worktree its clone
    /// registers; `excludes` the profile's `copy_exclude`.
    pub fn new(source: &Path, worktrees: &[PathBuf], excludes: &[String]) -> Result<Filter> {
        let include_path = source.join(".worktreeinclude");
        let include = match fs::symlink_metadata(&include_path) {
            Ok(meta) if meta.is_file() => {
                let text = fs::read_to_string(&include_path)
                    .with_context(|| format!("cannot read {} as UTF-8", include_path.display()))?;
                Some(Include::parse(source, &text)?)
            }
            Ok(_) => bail!("{} is not a regular file", include_path.display()),
            Err(err) if err.kind() == ErrorKind::NotFound => None,
            Err(err) => {
                return Err(err).with_context(|| format!("cannot read {}", include_path.display()))
            }
        };
        let exclude = if excludes.is_empty() {
            None
        } else {
            let mut builder = GitignoreBuilder::new(source);
            for pattern in excludes {
                builder
                    .add_line(None, pattern)
                    .with_context(|| format!("invalid copy_exclude pattern {pattern:?}"))?;
            }
            Some(
                builder
                    .build()
                    .context("cannot build the copy_exclude matcher")?,
            )
        };
        let source_real = fs::canonicalize(source).unwrap_or_else(|_| source.to_path_buf());
        let nested = worktrees
            .iter()
            .filter_map(|path| {
                let real = fs::canonicalize(path).unwrap_or_else(|_| path.clone());
                let rel = real.strip_prefix(&source_real).ok()?;
                (!rel.as_os_str().is_empty()).then(|| rel.to_path_buf())
            })
            .collect();
        Ok(Filter {
            include,
            exclude,
            nested,
        })
    }

    /// True when the entry must never be copied, wherever it was found.
    pub fn excluded(&self, rel: &Path, is_dir: bool) -> bool {
        let builtin = |name: &std::ffi::OsStr| BUILTIN_EXCLUDES.iter().any(|b| name == *b);
        if let Some(parent) = rel.parent() {
            if parent.iter().any(builtin) {
                return true;
            }
        }
        if is_dir && rel.file_name().is_some_and(builtin) {
            return true;
        }
        // A nested worktree and everything in it; its ancestors stay, so
        // their other entries are still copied.
        if self.nested.iter().any(|nested| rel.starts_with(nested)) {
            return true;
        }
        self.exclude
            .as_ref()
            .is_some_and(|m| m.matched_path_or_any_parents(rel, is_dir).is_ignore())
    }
}

/// What a copy did, for the progress line.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Report {
    pub files: u64,
    pub bytes: u64,
    /// Files whose data the filesystem shared instead of writing it.
    pub reflinked: u64,
    /// Files that were written byte for byte.
    pub written: u64,
    /// Entries left alone because the destination already had them.
    pub kept: u64,
    /// The first few per-entry failures; the copy carries on past them.
    pub errors: Vec<String>,
}

impl Report {
    pub fn summary(&self) -> String {
        let mut text = format!(
            "copied {} file(s), {} ({} reflinked, {} written)",
            self.files,
            human_bytes(self.bytes),
            self.reflinked,
            self.written
        );
        if self.kept > 0 {
            text.push_str(&format!("; kept {} existing", self.kept));
        }
        text
    }
}

fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// How the walk treats an entry.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Copy the entry and everything below it.
    All,
    /// Enter the folder and copy only what `.worktreeinclude` selects.
    Filter,
}

/// One file or symlink to copy.
struct Job {
    from: PathBuf,
    to: PathBuf,
}

/// Plan and run the copy from `source` to `dest`. `candidates` are the
/// relative ignored entries git listed in `source`.
pub fn copy(
    source: &Path,
    dest: &Path,
    candidates: &[(PathBuf, bool)],
    filter: &Filter,
) -> Result<Report> {
    let mut report = Report::default();
    let mut jobs = Vec::new();
    let mut safe_dirs = HashSet::new();
    let mut stack: Vec<(PathBuf, bool, Mode)> = Vec::new();

    for (rel, is_dir) in candidates.iter().rev() {
        let mode = match &filter.include {
            None => Some(Mode::All),
            Some(include) if include.selects(rel, *is_dir) => Some(Mode::All),
            Some(include) if *is_dir && include.reaches_inside(rel) => Some(Mode::Filter),
            Some(_) => None,
        };
        if let Some(mode) = mode {
            stack.push((rel.clone(), *is_dir, mode));
        }
    }

    while let Some((rel, is_dir, mode)) = stack.pop() {
        if filter.excluded(&rel, is_dir) {
            continue;
        }
        let from = source.join(&rel);
        if !is_dir {
            match safe_parent(dest, &rel, &mut safe_dirs) {
                Ok(()) => jobs.push(Job {
                    from,
                    to: dest.join(&rel),
                }),
                Err(err) => push_error(&mut report, format!("{}: {err:#}", rel.display())),
            }
            continue;
        }

        if mode == Mode::All {
            if let Err(err) = safe_dir(dest, &rel, &mut safe_dirs) {
                push_error(&mut report, format!("{}: {err:#}", rel.display()));
                continue;
            }
        }
        let entries = match fs::read_dir(&from) {
            Ok(entries) => entries,
            Err(err) if err.kind() == ErrorKind::NotFound => continue,
            Err(err) => {
                push_error(&mut report, format!("{}: {err}", rel.display()));
                continue;
            }
        };
        let mut children = Vec::new();
        for entry in entries {
            let Ok(entry) = entry else { continue };
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let child = rel.join(entry.file_name());
            // A symlink is a leaf: copied as a link, never followed.
            let child_dir = kind.is_dir();
            let child_mode = match (mode, &filter.include) {
                (Mode::All, _) => Some(Mode::All),
                (Mode::Filter, Some(include)) if include.selects(&child, child_dir) => {
                    Some(Mode::All)
                }
                (Mode::Filter, Some(include)) if child_dir && include.reaches_inside(&child) => {
                    Some(Mode::Filter)
                }
                _ => None,
            };
            if let Some(child_mode) = child_mode {
                children.push((child, child_dir, child_mode));
            }
        }
        children.sort_by(|a, b| b.0.cmp(&a.0));
        stack.extend(children);
    }

    run_jobs(jobs, &mut report);
    Ok(report)
}

fn push_error(report: &mut Report, message: String) {
    if report.errors.len() < 10 {
        report.errors.push(message);
    }
}

/// Create `dest/rel` and its parents, refusing to go through a symlink.
fn safe_dir(dest: &Path, rel: &Path, safe: &mut HashSet<PathBuf>) -> Result<()> {
    let mut current = PathBuf::new();
    for component in rel.components() {
        current.push(component);
        if safe.contains(&current) {
            continue;
        }
        let path = dest.join(&current);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_symlink() => {
                bail!(
                    "{} is a symlink in the destination; not writing through it",
                    path.display()
                )
            }
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => bail!("{} exists and is not a directory", path.display()),
            Err(err) if err.kind() == ErrorKind::NotFound => fs::create_dir(&path)
                .with_context(|| format!("cannot create {}", path.display()))?,
            Err(err) => return Err(err).with_context(|| format!("cannot read {}", path.display())),
        }
        safe.insert(current.clone());
    }
    Ok(())
}

/// Make sure the parent of `dest/rel` exists and is reached without a symlink.
fn safe_parent(dest: &Path, rel: &Path, safe: &mut HashSet<PathBuf>) -> Result<()> {
    match rel.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => safe_dir(dest, parent, safe),
        _ => Ok(()),
    }
}

/// Copy every job on a small pool of threads, then fold the counts in.
fn run_jobs(jobs: Vec<Job>, report: &mut Report) {
    let next = AtomicUsize::new(0);
    let files = AtomicU64::new(0);
    let bytes = AtomicU64::new(0);
    let reflinked = AtomicU64::new(0);
    let written = AtomicU64::new(0);
    let kept = AtomicU64::new(0);
    let errors = Mutex::new(Vec::new());

    std::thread::scope(|scope| {
        for _ in 0..COPY_THREADS.min(jobs.len().max(1)) {
            scope.spawn(|| loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                let Some(job) = jobs.get(index) else { break };
                match copy_leaf(&job.from, &job.to) {
                    Ok(Leaf::Copied { size, shared }) => {
                        files.fetch_add(1, Ordering::Relaxed);
                        bytes.fetch_add(size, Ordering::Relaxed);
                        if shared {
                            reflinked.fetch_add(1, Ordering::Relaxed);
                        } else {
                            written.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    Ok(Leaf::Link) => {
                        files.fetch_add(1, Ordering::Relaxed);
                    }
                    Ok(Leaf::Kept) => {
                        kept.fetch_add(1, Ordering::Relaxed);
                    }
                    Ok(Leaf::Skipped) => {}
                    Err(err) => {
                        if let Ok(mut errors) = errors.lock() {
                            if errors.len() < 10 {
                                errors.push(format!("{}: {err:#}", job.from.display()));
                            }
                        }
                    }
                }
            });
        }
    });

    report.files += files.into_inner();
    report.bytes += bytes.into_inner();
    report.reflinked += reflinked.into_inner();
    report.written += written.into_inner();
    report.kept += kept.into_inner();
    for error in errors.into_inner().unwrap_or_default() {
        push_error(report, error);
    }
}

enum Leaf {
    Copied {
        size: u64,
        shared: bool,
    },
    Link,
    Kept,
    /// The source vanished or is not a file or symlink (a socket, a FIFO).
    Skipped,
}

/// Copy one file or symlink, keeping an existing destination.
fn copy_leaf(from: &Path, to: &Path) -> Result<Leaf> {
    if fs::symlink_metadata(to).is_ok() {
        return Ok(Leaf::Kept);
    }
    let meta = match fs::symlink_metadata(from) {
        Ok(meta) => meta,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Leaf::Skipped),
        Err(err) => return Err(err).context("cannot read the source"),
    };
    if meta.file_type().is_symlink() {
        let target = fs::read_link(from).context("cannot read the link")?;
        symlink(&target, to).context("cannot create the link")?;
        return Ok(Leaf::Link);
    }
    if !meta.is_file() {
        return Ok(Leaf::Skipped);
    }
    let fallback = match reflink_copy::reflink_or_copy(from, to) {
        Ok(fallback) => fallback,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Leaf::Skipped),
        Err(err) => return Err(err).context("cannot copy"),
    };
    // reflink and the byte copy write the time of the copy; build tools
    // compare times, so the copy keeps the source's.
    if let Ok(modified) = meta.modified() {
        fs::File::open(to)
            .and_then(|file| file.set_modified(modified))
            .context("cannot set the modification time")?;
    }
    fs::set_permissions(to, meta.permissions()).context("cannot set permissions")?;
    Ok(Leaf::Copied {
        size: meta.len(),
        shared: fallback.is_none(),
    })
}

#[cfg(unix)]
fn symlink(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(not(unix))]
fn symlink(_target: &Path, _link: &Path) -> std::io::Result<()> {
    Err(std::io::Error::new(
        ErrorKind::Unsupported,
        "symlinks are copied only on Unix",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lit(line: &str) -> Option<(Vec<String>, bool)> {
        literal_path(line)
    }

    fn parts(items: &[&str], deeper: bool) -> Option<(Vec<String>, bool)> {
        Some((items.iter().map(|s| s.to_string()).collect(), deeper))
    }

    #[test]
    fn anchored_lines_name_their_literal_components() {
        assert_eq!(
            lit("node_modules/.cache/"),
            parts(&["node_modules", ".cache"], false)
        );
        assert_eq!(
            lit("/node_modules/.cache"),
            parts(&["node_modules", ".cache"], false)
        );
        assert_eq!(lit("node_modules/*/cache"), parts(&["node_modules"], true));
        assert_eq!(lit("/node_modules"), parts(&["node_modules"], false));
        assert_eq!(
            lit("target/debug/build"),
            parts(&["target", "debug", "build"], false)
        );
    }

    #[test]
    fn unanchored_wildcard_comment_and_negated_lines_name_nothing() {
        assert_eq!(lit(".env"), None);
        assert_eq!(lit("cache/"), None);
        assert_eq!(lit("**/x.json"), None);
        assert_eq!(lit("*/cache/"), None);
        assert_eq!(lit("# node_modules/.cache"), None);
        assert_eq!(lit("!node_modules/.cache"), None);
        assert_eq!(lit(""), None);
    }

    #[test]
    fn a_line_reaches_inside_only_the_folders_it_names() {
        let root = Path::new("/src");
        let include = Include::parse(
            root,
            "node_modules/.cache/\n*/cache/\n**/x.json\n.env\n/dist\nvendor/*/lib\n",
        )
        .expect("parse");
        assert!(include.reaches_inside(Path::new("node_modules")));
        assert!(!include.reaches_inside(Path::new("node_modules/.cache")));
        assert!(!include.reaches_inside(Path::new("target")));
        assert!(!include.reaches_inside(Path::new("build")));
        assert!(
            !include.reaches_inside(Path::new("dist")),
            "the folder itself is a select"
        );
        assert!(include.reaches_inside(Path::new("vendor")));
        assert!(include.reaches_inside(Path::new("vendor/x")));
        assert!(!include.reaches_inside(Path::new("other/x")));
    }

    #[test]
    fn selection_follows_gitignore_rules_with_negation() {
        let root = Path::new("/src");
        let include = Include::parse(root, ".env*\n!.env.local\nnode_modules/\n").expect("parse");
        assert!(include.selects(Path::new(".env"), false));
        assert!(include.selects(Path::new(".env.prod"), false));
        assert!(!include.selects(Path::new(".env.local"), false));
        assert!(include.selects(Path::new("node_modules"), true));
        assert!(include.selects(Path::new("node_modules/react/index.js"), false));
        assert!(!include.selects(Path::new("target"), true));
    }

    #[test]
    fn builtin_and_nested_worktree_folders_are_excluded() {
        let filter = Filter {
            include: None,
            exclude: None,
            nested: vec![PathBuf::from("vendor/inner")],
        };
        assert!(filter.excluded(Path::new(".jj"), true));
        assert!(filter.excluded(Path::new("deep/.hg/store"), false));
        assert!(!filter.excluded(Path::new("vendor"), true), "an ancestor");
        assert!(filter.excluded(Path::new("vendor/inner"), true));
        assert!(filter.excluded(Path::new("vendor/inner/a.o"), false));
        assert!(!filter.excluded(Path::new("vendor/other"), true));
        assert!(
            !filter.excluded(Path::new(".jj"), false),
            "a file named .jj is fine"
        );
    }

    #[test]
    fn human_bytes_picks_a_unit() {
        assert_eq!(human_bytes(0), "0 B");
        assert_eq!(human_bytes(2048), "2.0 KiB");
        assert_eq!(human_bytes(5 * 1024 * 1024 * 1024), "5.0 GiB");
    }
}
