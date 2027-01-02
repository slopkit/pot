//! Which devenv pot runs, and fetching one when the host has none.
//!
//! The pot download holds pot alone. devenv is a second cram app of the same
//! release, `pot-devenv`, fetched once per pot version into pot's data
//! directory. The fetched file is a devenv executable: cram's launcher around
//! devenv's closure, which also gives the Nix in devenv a writable private
//! store on a host without `/nix`.
//!
//! The order, see [`resolve`]: `POT_DEVENV`, a devenv 2.4 or newer on `PATH`,
//! the fetched one of this pot version, and only then a fetch.
//!
//! pot has no download, checksum or signature code of its own. The fetch is
//! [`cram_core::update::offered`], the check an installed cram app runs on its
//! own update: the pointer below the update address, the fingerprint, every
//! NAR hash, and a signature by a key this build was made with.

use std::fs::{self, File};
use std::io::{Cursor, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use cram_core::settings::Ref;
use serde::Deserialize;

use crate::exec::{self, Runner};
use crate::progress::Progress;

/// The cram app that carries devenv, as `cram.toml` names it.
pub const APP: &str = "pot-devenv";

/// The oldest devenv pot works with: per-thread projects need `--from`.
pub const MIN_DEVENV: (u32, u32) = (2, 4);

/// Size of the pot-devenv download in MB, for the notice before a fetch.
/// Measured for `devenvForPot` in flake.nix (nixpkgs devenv 2.4.0, 71 store
/// paths): 70,655,202 bytes. Raise or lower it with that binding.
pub const DOWNLOAD_MB: u32 = 71;

/// The release manifest this pot was built from. It names the update address
/// of `pot-devenv` and the keys its releases are signed with, so pot and the
/// release cannot disagree about them.
const CRAM_TOML: &str = include_str!("../cram.toml");

/// Where pot-devenv is published and what a copy of it must satisfy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Channel {
    /// The update address (`<base>/versions/<version>` is a pointer to the
    /// artifact), or a local artifact file.
    pub base: String,
    /// The version to fetch: this pot's, the one it was tested with.
    pub version: String,
    /// SSH public keys a release may be signed with. Empty: unsigned releases.
    pub trusted_keys: Vec<String>,
}

impl Channel {
    /// The channel of this build: `cram.toml`'s `pot-devenv` app and
    /// `[project].trusted_keys`. `POT_DEVENV_URL` replaces the address, for a
    /// mirror or a downloaded file; the keys stay.
    pub fn of_this_build() -> Result<Channel> {
        let mut channel = Channel::from_manifest(CRAM_TOML, env!("CARGO_PKG_VERSION"))?;
        if let Some(base) = env_nonempty("POT_DEVENV_URL") {
            channel.base = base;
        }
        Ok(channel)
    }

    fn from_manifest(text: &str, version: &str) -> Result<Channel> {
        #[derive(Deserialize)]
        struct Manifest {
            #[serde(default)]
            project: Project,
            #[serde(default)]
            app: Vec<App>,
        }
        #[derive(Default, Deserialize)]
        struct Project {
            #[serde(default)]
            trusted_keys: Vec<String>,
        }
        #[derive(Deserialize)]
        struct App {
            name: String,
            update_url: Option<String>,
            domain: Option<String>,
        }
        let manifest: Manifest = toml::from_str(text).context("parsing the built-in cram.toml")?;
        let app = manifest
            .app
            .into_iter()
            .find(|app| app.name == APP)
            .with_context(|| format!("the built-in cram.toml has no app `{APP}`"))?;
        let base = match (app.update_url, app.domain) {
            (Some(url), _) => url.trim_end_matches('/').to_string(),
            (None, Some(domain)) => format!("https://{domain}/.well-known/cram"),
            (None, None) => bail!("app `{APP}` in the built-in cram.toml has no update address"),
        };
        Ok(Channel {
            base,
            version: version.to_string(),
            trusted_keys: manifest.project.trusted_keys,
        })
    }

    /// The address a person downloads from: the pointer for an update address,
    /// the file itself otherwise.
    pub fn url(&self) -> String {
        if cram_core::http::is_http(&self.base) {
            Ref::Version(self.version.clone()).url(&self.base)
        } else {
            self.base.clone()
        }
    }
}

/// Where the devenv pot runs came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// `POT_DEVENV`.
    Env,
    /// `devenv` on `PATH`, 2.4 or newer.
    Path,
    /// The pot-devenv of this pot version in pot's data directory.
    Fetched,
}

/// A devenv pot can run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Devenv {
    /// The program to execute.
    pub program: String,
    pub source: Source,
}

/// What the host offers, before any download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    Ready(Devenv),
    /// Nothing usable. `too_old` is the version line of a `devenv` on `PATH`
    /// older than 2.4, which pot does not use.
    Missing {
        too_old: Option<String>,
    },
}

/// What [`resolve`] looks at. The real host is [`Host::read`]; tests fill it
/// in by hand.
#[derive(Debug, Clone, Default)]
pub struct Host {
    /// `POT_DEVENV`, when set.
    pub env: Option<String>,
    /// The version line of `devenv --version` for the `devenv` on `PATH`.
    pub on_path: Option<String>,
    /// The fetched pot-devenv of this pot version, when the file exists.
    pub fetched: Option<PathBuf>,
}

impl Host {
    /// Look at this host. Runs `devenv --version` only when `POT_DEVENV` is
    /// unset and `PATH` has a devenv.
    pub fn read(runner: &dyn Runner) -> Host {
        let env = std::env::var("POT_DEVENV").ok();
        let on_path = if env.is_none() && exec::program_exists("devenv") {
            exec::version_line("devenv", runner)
        } else {
            None
        };
        let fetched = fetched_path(env!("CARGO_PKG_VERSION")).filter(|path| path.is_file());
        Host {
            env,
            on_path,
            fetched,
        }
    }
}

/// The devenv to use on `host`, in pot's order: `POT_DEVENV` always wins, even
/// when it names nothing (the user asked for that one); then a devenv on
/// `PATH` that is new enough; then the one pot fetched for this version.
pub fn resolve(host: &Host) -> Found {
    if let Some(program) = &host.env {
        return Found::Ready(Devenv {
            program: program.clone(),
            source: Source::Env,
        });
    }
    let mut too_old = None;
    if let Some(line) = &host.on_path {
        match exec::version(line) {
            Some(found) if found < MIN_DEVENV => too_old = Some(line.clone()),
            // A devenv whose version line pot cannot read is the user's own
            // build: trust it, as pot always has.
            _ => {
                return Found::Ready(Devenv {
                    program: "devenv".to_string(),
                    source: Source::Path,
                })
            }
        }
    }
    if let Some(path) = &host.fetched {
        return Found::Ready(Devenv {
            program: path.display().to_string(),
            source: Source::Fetched,
        });
    }
    Found::Missing { too_old }
}

/// The devenv of this host without a download.
pub fn locate(runner: &dyn Runner) -> Found {
    resolve(&Host::read(runner))
}

/// The devenv to ask about, or to stop, a stack that may already run:
/// [`locate`], else a pot-devenv that another pot version fetched. After
/// `pot update` that one started the stack, and this version's own is not
/// there before the next `pot up`.
pub fn locate_for_running_stack(runner: &dyn Runner) -> Found {
    match locate(runner) {
        Found::Missing { too_old } => match newest_fetched() {
            Some(path) => Found::Ready(Devenv {
                program: path.display().to_string(),
                source: Source::Fetched,
            }),
            None => Found::Missing { too_old },
        },
        ready => ready,
    }
}

/// The pot-devenv fetched last, of any pot version.
fn newest_fetched() -> Option<PathBuf> {
    fs::read_dir(store_dir()?)
        .ok()?
        .flatten()
        .map(|entry| entry.path().join(APP))
        .filter(|path| path.is_file())
        .max_by_key(|path| fs::metadata(path).and_then(|meta| meta.modified()).ok())
}

/// The devenv to run, fetched first when the host has none. Fails before any
/// worktree is written when there is none and none can be fetched.
pub fn ensure(progress: &Progress, runner: &dyn Runner) -> Result<String> {
    match locate(runner) {
        Found::Ready(devenv) => {
            if devenv.source == Source::Env {
                exec::require(&devenv.program, &missing_hint())?;
            }
            Ok(devenv.program)
        }
        Found::Missing { too_old } => {
            if let Some(line) = too_old {
                progress.info(format!(
                    "`devenv` on PATH is {line}, older than {}.{}; not using it",
                    MIN_DEVENV.0, MIN_DEVENV.1
                ));
            }
            let path = fetch_for_this_build(progress)?;
            Ok(path.display().to_string())
        }
    }
}

/// `pot fetch-devenv [--from <file or address>]`: make sure the pot-devenv of
/// this version is in the data directory, then say which devenv pot uses.
pub fn fetch_command(from: Option<&str>, progress: &Progress, runner: &dyn Runner) -> Result<()> {
    let path = match fetched_path(env!("CARGO_PKG_VERSION")).filter(|path| path.is_file()) {
        Some(path) => {
            if let Some(from) = from {
                progress.info(format!(
                    "the devenv for pot {} is already here; {from} is not used",
                    env!("CARGO_PKG_VERSION")
                ));
            }
            path
        }
        None => {
            let mut channel = Channel::of_this_build()?;
            if let Some(from) = from {
                channel.base = from.to_string();
            }
            if offline() && cram_core::http::is_http(&channel.base) {
                bail!(
                    "POT_OFFLINE forbids fetching {}\nhint: {}",
                    channel.url(),
                    missing_hint()
                );
            }
            fetch_announced("fetching the devenv", &channel, progress)?
        }
    };
    println!("{}", path.display());
    match locate(runner) {
        Found::Ready(devenv) if devenv.source != Source::Fetched => progress.info(format!(
            "pot still runs {} ({}), which comes first",
            devenv.program,
            devenv.source.label()
        )),
        _ => {}
    }
    Ok(())
}

impl Source {
    /// How `pot doctor` names the source.
    pub fn label(self) -> &'static str {
        match self {
            Source::Env => "POT_DEVENV",
            Source::Path => "on PATH",
            Source::Fetched => "fetched by pot",
        }
    }
}

/// True when a pot-devenv exists for this build: cram artifacts are
/// `linux-amd64` only.
pub fn fetchable() -> bool {
    cfg!(all(target_os = "linux", target_arch = "x86_64"))
}

/// True when the user forbade downloads with `POT_OFFLINE`.
pub fn offline() -> bool {
    env_nonempty("POT_OFFLINE").is_some_and(|value| value != "0")
}

/// What to do about a missing devenv, for an error or for `pot doctor`.
pub fn missing_hint() -> String {
    let own = own_devenv_hint();
    if !fetchable() {
        return own;
    }
    match Channel::of_this_build() {
        Ok(channel) => format!(
            "run `pot fetch-devenv` with a network connection (about {DOWNLOAD_MB} MB, once \
             per pot version; it does not use HTTP_PROXY or HTTPS_PROXY); or, behind a proxy \
             or without a network, download the file that {} names, and its `.sig`, and run \
             `pot fetch-devenv --from <file>`; or {own}",
            channel.url()
        ),
        Err(_) => own,
    }
}

fn own_devenv_hint() -> String {
    format!(
        "install devenv {}.{} or newer (e.g. `nix profile add nixpkgs#devenv`) or set POT_DEVENV",
        MIN_DEVENV.0, MIN_DEVENV.1
    )
}

/// `<data>/slopkit/pot-devenv/<version>/pot-devenv`, where `<data>` is
/// `$XDG_DATA_HOME`, else `~/.local/share`. `None` without either.
pub fn fetched_path(version: &str) -> Option<PathBuf> {
    Some(store_dir()?.join(version).join(APP))
}

/// The directory that holds one subdirectory per fetched version. It is a
/// sibling of the default `threads_dir` (`slopkit/pot/<stack>`), so no stack
/// name can collide with it.
fn store_dir() -> Option<PathBuf> {
    let absolute = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let data = absolute("XDG_DATA_HOME")
        .or_else(|| absolute("HOME").map(|home| home.join(".local/share")))?;
    Some(data.join("slopkit").join(APP))
}

fn fetch_for_this_build(progress: &Progress) -> Result<PathBuf> {
    if !fetchable() {
        bail!("`devenv` is not executable\nhint: {}", missing_hint());
    }
    if offline() {
        bail!(
            "this host has no devenv {}.{} or newer, and POT_OFFLINE forbids fetching it\nhint: {}",
            MIN_DEVENV.0,
            MIN_DEVENV.1,
            missing_hint()
        );
    }
    let notice = format!(
        "this host has no devenv {}.{} or newer; fetching the one",
        MIN_DEVENV.0, MIN_DEVENV.1
    );
    fetch_announced(&notice, &Channel::of_this_build()?, progress)
}

/// Fetch with the notice a download deserves. The notice survives `--quiet`:
/// it is the one line that explains a long first `pot up`.
fn fetch_announced(notice: &str, channel: &Channel, progress: &Progress) -> Result<PathBuf> {
    let dir = store_dir().context(
        "cannot tell where to keep the fetched devenv: set HOME or XDG_DATA_HOME to an absolute path",
    )?;
    eprintln!(
        "pot: {notice} for pot {} from {} (about {DOWNLOAD_MB} MB, once per pot version)",
        channel.version,
        channel.url()
    );
    let fetched = progress.task(
        format!("fetching devenv for pot {}", channel.version),
        || fetch(channel, &dir),
    );
    fetched.map_err(|err| {
        let hint = failed_fetch_hint(&err, channel);
        err.context(format!("cannot fetch devenv\nhint: {hint}"))
    })
}

fn failed_fetch_hint(err: &anyhow::Error, channel: &Channel) -> String {
    if err.is::<DoesNotStart>() {
        return format!(
            "the download is good; fix what its first run reports and try again, or {}",
            own_devenv_hint()
        );
    }
    // A pot built between two releases has a version nobody published:
    // fetching again cannot help there. A 404 for a file the pointer names is
    // a broken release or mirror instead.
    let no_pointer = format!("GET {} failed: HTTP 404", channel.url());
    if err.root_cause().to_string() == no_pointer {
        return format!(
            "no pot-devenv is published for pot {} (a build between releases has none); {}",
            channel.version,
            own_devenv_hint()
        );
    }
    missing_hint()
}

/// The checked download ran once and failed, for example because the disk is
/// too full for its closure. Holds how, and what it said.
#[derive(Debug)]
struct DoesNotStart(String);

impl std::fmt::Display for DoesNotStart {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the fetched devenv does not start: {}", self.0)
    }
}

impl std::error::Error for DoesNotStart {}

/// Fetch the pot-devenv of `channel.version` into `<dir>/<version>/pot-devenv`
/// and return that path.
///
/// cram checks the download ([`cram_core::update::offered`]): that it is the
/// app `pot-devenv`, that its fingerprint covers its payload, that every NAR
/// has its declared hash, and, when `trusted_keys` is not empty, that one of
/// them signed the file. pot adds the version check and puts the file in
/// place.
///
/// Two pot processes may get here at once. A lock on `<dir>/.lock` lets one
/// download and [`unpack`] while the other waits and then finds the file. The
/// file appears under its name only by a rename, and last: whoever sees it,
/// locked or not, sees all of it and finds its closure unpacked. A file that
/// does not start is an error and is not kept.
pub fn fetch(channel: &Channel, dir: &Path) -> Result<PathBuf> {
    let home = dir.join(&channel.version);
    let target = home.join(APP);
    fs::create_dir_all(&home).with_context(|| format!("creating {}", home.display()))?;

    // Held until this function returns. A filesystem that cannot lock (some
    // network mounts) costs a second download at worst.
    let lock = File::create(dir.join(".lock")).ok();
    if lock.as_ref().is_some_and(|lock| lock.lock().is_ok()) {
        remove_interrupted(&home);
    }
    if target.is_file() {
        return Ok(target);
    }

    let bytes = cram_core::update::offered(
        &channel.base,
        &Ref::Version(channel.version.clone()),
        APP,
        &channel.trusted_keys,
    )?;
    let manifest = cram_core::artifact::read_manifest(&mut Cursor::new(&bytes))?;
    if manifest.version != channel.version {
        bail!(
            "{} offers {APP} {}, but this pot needs {}",
            channel.url(),
            manifest.version,
            channel.version
        );
    }

    let staged = home.join(format!(".{APP}.{}.new", std::process::id()));
    let writing = || format!("writing {}", target.display());
    let installed = write_executable(&staged, &bytes)
        .with_context(writing)
        .and_then(|()| unpack(&staged))
        .and_then(|()| fs::rename(&staged, &target).with_context(writing));
    if installed.is_err() {
        let _ = fs::remove_file(&staged);
    }
    installed?;
    remove_other_versions(dir, &channel.version);
    Ok(target)
}

/// Remove the staged files of fetches that were interrupted. The caller holds
/// the lock, so none of them is in use.
fn remove_interrupted(home: &Path) {
    for entry in fs::read_dir(home).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(&format!(".{APP}.")) && name.ends_with(".new") {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn write_executable(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = File::create(path)?;
    file.write_all(bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o755))?;
    }
    // On disk before the rename: a power cut must not leave an empty file
    // under the final name.
    file.sync_all()?;
    Ok(())
}

/// Run the checked file once, so that cram's launcher unpacks devenv's closure
/// into its store now. The launcher does that without a lock: when two
/// `pot up` are the first to run the file, one of them fails.
fn unpack(file: &Path) -> Result<()> {
    let mut run = Command::new(file);
    run.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    // A child that another thread is just starting holds a copy of the
    // descriptor this file was written through, and Linux runs no file that is
    // open for writing. It is over when that child has started.
    let mut tries = 0;
    let output = loop {
        match run.output() {
            Err(err) if err.kind() == ErrorKind::ExecutableFileBusy && tries < 500 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(10));
            }
            done => break done.map_err(|err| DoesNotStart(err.to_string()))?,
        }
    };
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr);
        return Err(DoesNotStart(format!("{}\n{}", output.status, said.trim())).into());
    }
    Ok(())
}

/// A fetched devenv is over 100 MB and belongs to one pot version: once the
/// current one is in place, the older ones go. Best effort.
fn remove_other_versions(dir: &Path, keep: &str) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if is_dir && entry.file_name() != keep {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

fn env_nonempty(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready(program: &str, source: Source) -> Found {
        Found::Ready(Devenv {
            program: program.to_string(),
            source,
        })
    }

    fn host(env: Option<&str>, on_path: Option<&str>, fetched: Option<&str>) -> Host {
        Host {
            env: env.map(str::to_string),
            on_path: on_path.map(str::to_string),
            fetched: fetched.map(PathBuf::from),
        }
    }

    const NEW: &str = "devenv 2.4.0 (x86_64-linux)";
    const OLD: &str = "devenv 1.11.2 (x86_64-linux)";
    const FETCHED: &str = "/data/slopkit/pot-devenv/0.7.0/pot-devenv";

    #[test]
    fn pot_devenv_wins_over_everything() {
        let found = resolve(&host(Some("/opt/devenv"), Some(NEW), Some(FETCHED)));
        assert_eq!(found, ready("/opt/devenv", Source::Env));
    }

    #[test]
    fn a_new_devenv_on_path_wins_over_the_fetched_one() {
        let found = resolve(&host(None, Some(NEW), Some(FETCHED)));
        assert_eq!(found, ready("devenv", Source::Path));
        let newer = resolve(&host(None, Some("devenv 3.0.1"), Some(FETCHED)));
        assert_eq!(newer, ready("devenv", Source::Path));
    }

    #[test]
    fn an_old_devenv_on_path_is_passed_over_for_the_fetched_one() {
        let found = resolve(&host(None, Some(OLD), Some(FETCHED)));
        assert_eq!(found, ready(FETCHED, Source::Fetched));
        let edge = resolve(&host(None, Some("devenv 2.3.9"), Some(FETCHED)));
        assert_eq!(edge, ready(FETCHED, Source::Fetched));
    }

    #[test]
    fn the_fetched_one_is_used_when_path_has_none() {
        let found = resolve(&host(None, None, Some(FETCHED)));
        assert_eq!(found, ready(FETCHED, Source::Fetched));
    }

    #[test]
    fn nothing_usable_is_missing_and_names_the_old_one() {
        assert_eq!(
            resolve(&host(None, None, None)),
            Found::Missing { too_old: None }
        );
        assert_eq!(
            resolve(&host(None, Some(OLD), None)),
            Found::Missing {
                too_old: Some(OLD.to_string())
            }
        );
    }

    #[test]
    fn a_devenv_with_an_unreadable_version_is_trusted() {
        let found = resolve(&host(None, Some("devenv (my own build)"), Some(FETCHED)));
        assert_eq!(found, ready("devenv", Source::Path));
    }

    /// pot trusts one release key, so only a unit test sees the hint for a
    /// signed file that does not start.
    #[test]
    fn a_failed_fetch_says_what_helps() {
        let channel = Channel {
            base: "https://d.example".to_string(),
            version: "1.0.0".to_string(),
            trusted_keys: Vec::new(),
        };
        let hint = |err: anyhow::Error| failed_fetch_hint(&err, &channel);

        let starts_not = hint(DoesNotStart("exit status: 1\nNo space left".to_string()).into());
        assert!(starts_not.contains("its first run"), "{starts_not}");
        assert!(!starts_not.contains("network"), "{starts_not}");

        let pointer = anyhow::anyhow!("GET {} failed: HTTP 404", channel.url());
        assert!(hint(pointer).contains("no pot-devenv is published"));
        let file = anyhow::anyhow!("GET https://d.example/pot-devenv.sig failed: HTTP 404");
        assert_eq!(hint(file), missing_hint());
    }

    /// The release and this build must agree: pot fetches the pot-devenv with
    /// its own version from the address and with the keys `cram.toml` names.
    #[test]
    fn the_channel_is_the_one_cram_toml_releases_to() {
        #[derive(Deserialize)]
        struct Manifest {
            app: Vec<App>,
        }
        #[derive(Deserialize)]
        struct App {
            name: String,
            version: String,
            relocatable: Option<bool>,
        }
        let manifest: Manifest = toml::from_str(CRAM_TOML).unwrap();
        let version = env!("CARGO_PKG_VERSION");
        for app in &manifest.app {
            assert_eq!(app.version, version, "app {} in cram.toml", app.name);
        }
        let pot = manifest.app.iter().find(|app| app.name == "pot").unwrap();
        assert_eq!(pot.relocatable, Some(true), "pot runs outside a sandbox");

        let channel = Channel::from_manifest(CRAM_TOML, version).unwrap();
        assert_eq!(
            channel.base,
            "https://pot.slopkit.dev/devenv/.well-known/cram"
        );
        assert_eq!(
            channel.url(),
            format!("https://pot.slopkit.dev/devenv/.well-known/cram/versions/{version}")
        );
        assert!(
            !channel.trusted_keys.is_empty(),
            "pot-devenv must be signed: pot runs what it fetches"
        );
        for key in &channel.trusted_keys {
            cram_core::sign::normalize_key(key).unwrap();
        }
    }

    #[test]
    fn a_manifest_without_the_app_is_an_error() {
        let text = "[[app]]\nname = \"pot\"\ndomain = \"pot.example\"\n";
        assert!(Channel::from_manifest(text, "1.0.0").is_err());
        let by_domain = "[[app]]\nname = \"pot-devenv\"\ndomain = \"d.example\"\n";
        assert_eq!(
            Channel::from_manifest(by_domain, "1.0.0").unwrap().url(),
            "https://d.example/.well-known/cram/versions/1.0.0"
        );
    }

    #[test]
    fn a_local_file_is_its_own_address() {
        let channel = Channel {
            base: "/tmp/pot-devenv-linux-amd64".to_string(),
            version: "1.0.0".to_string(),
            trusted_keys: Vec::new(),
        };
        assert_eq!(channel.url(), "/tmp/pot-devenv-linux-amd64");
    }

    #[test]
    fn version_reads_the_first_major_minor() {
        assert_eq!(exec::version(NEW), Some((2, 4)));
        assert_eq!(exec::version("devenv 10.12.3-rc1"), Some((10, 12)));
        assert_eq!(exec::version("devenv"), None);
    }
}
