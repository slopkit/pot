//! Which devenv pot runs, and the fetch of `pot-devenv`.
//!
//! The fetch tests serve a small artifact from a local channel, a `file://`
//! address or an HTTP server with cram's pointer layout, signed with a key the
//! test makes. The command tests run the pot binary, which trusts only the
//! release key in `cram.toml`: they cover the order, and that a download the
//! release key did not sign is refused.

mod helpers;

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use cram_core::manifest::{
    fingerprint, BinarySpec, Compat, GcPolicy, Manifest, StoreSpec, SCHEMA_VERSION,
};
use helpers::{stderr, stdout, write_program, Stack};
use pot::devenv::{fetch, Channel, APP};
use ssh_key::{private::Ed25519Keypair, HashAlg, LineEnding, PrivateKey};

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// A cram artifact of app `name`: a shell script as the launcher, so the file
/// runs, and a ZIP with the manifest alone.
fn artifact(name: &str, version: &str) -> Vec<u8> {
    artifact_with(name, version, |_| {})
}

fn artifact_with(name: &str, version: &str, change: impl FnOnce(&mut Manifest)) -> Vec<u8> {
    let launcher = "#!/bin/sh\necho 'devenv 2.4.0 (fetched)'\nexit 0\n";
    artifact_around(launcher, name, version, change)
}

/// [`artifact_with`] the shell script `launcher` in front. It must run `exit`
/// before its end: the ZIP follows it.
fn artifact_around(
    launcher: &str,
    name: &str,
    version: &str,
    change: impl FnOnce(&mut Manifest),
) -> Vec<u8> {
    use zip::write::SimpleFileOptions;
    let mut manifest = Manifest {
        schema_version: SCHEMA_VERSION,
        name: name.to_string(),
        version: version.to_string(),
        store: StoreSpec {
            universe: "standard".to_string(),
        },
        payload: Vec::new(),
        binary: BinarySpec {
            path: "/nix/store/x/bin/devenv".to_string(),
            argv: Vec::new(),
            cwd: None,
            relocatable: false,
        },
        services: None,
        env: Default::default(),
        compat: Compat {
            arch: "x86_64".to_string(),
            glibc_min: "2.17".to_string(),
        },
        fingerprint: fingerprint(name, version, &[]),
        gc: GcPolicy { max_age_days: 30 },
        licenses: Vec::new(),
        update: None,
    };
    change(&mut manifest);
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    writer
        .start_file(
            cram_core::artifact::MANIFEST_MEMBER,
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
        )
        .unwrap();
    writer
        .write_all(&manifest.to_json_bytes_pretty().unwrap())
        .unwrap();
    let zip = writer.finish().unwrap().into_inner();
    cram_core::artifact::assemble(launcher.as_bytes(), &zip)
}

/// A signing key and its public half in OpenSSH form.
fn key(seed: u8) -> (PrivateKey, String) {
    let key = PrivateKey::from(Ed25519Keypair::from_seed(&[seed; 32]));
    let public = key.public_key().to_openssh().unwrap();
    (key, public)
}

fn sign(key: &PrivateKey, bytes: &[u8]) -> String {
    key.sign(cram_core::sign::NAMESPACE, HashAlg::Sha512, bytes)
        .unwrap()
        .to_pem(LineEnding::LF)
        .unwrap()
}

/// Write `bytes` as `<dir>/pot-devenv-linux-amd64`, with `signature` beside
/// it, and return the file.
fn offer_file(dir: &Path, bytes: &[u8], signature: Option<&str>) -> PathBuf {
    let file = dir.join("pot-devenv-linux-amd64");
    fs::write(&file, bytes).unwrap();
    if let Some(signature) = signature {
        fs::write(dir.join("pot-devenv-linux-amd64.sig"), signature).unwrap();
    }
    file
}

fn channel(base: impl Into<String>, keys: &[&str]) -> Channel {
    Channel {
        base: base.into(),
        version: VERSION.to_string(),
        trusted_keys: keys.iter().map(|key| key.to_string()).collect(),
    }
}

/// An update address as a release lays it out: `versions/<version>` is a
/// one-line pointer to the artifact, whose signature has the same address
/// plus `.sig`, and is not there when `signature` is empty. Serves `requests`
/// connections, then returns the paths asked.
fn serve(
    bytes: Vec<u8>,
    signature: String,
    requests: usize,
) -> (String, std::thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let artifact_url = format!("{base}/packages/{APP}/{VERSION}/{APP}-linux-amd64");
    let server = std::thread::spawn(move || {
        let mut seen = Vec::new();
        for _ in 0..requests {
            let (mut sock, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(sock.try_clone().unwrap());
            let mut request = String::new();
            reader.read_line(&mut request).unwrap();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
            }
            let path = request.split(' ').nth(1).unwrap_or_default().to_string();
            let body: Option<Vec<u8>> = if path == format!("/versions/{VERSION}") {
                Some(artifact_url.clone().into_bytes())
            } else if path.ends_with("-linux-amd64") {
                Some(bytes.clone())
            } else if path.ends_with("-linux-amd64.sig") && !signature.is_empty() {
                Some(signature.clone().into_bytes())
            } else {
                None
            };
            let (status, body) = match body {
                Some(body) => ("200 OK", body),
                None => ("404 Not Found", Vec::new()),
            };
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            sock.write_all(head.as_bytes()).unwrap();
            sock.write_all(&body).unwrap();
            seen.push(path);
        }
        seen
    });
    (base, server)
}

fn error(result: anyhow::Result<PathBuf>) -> String {
    format!("{:#}", result.unwrap_err())
}

/// The files below `dir`, relative to it, sorted.
fn files(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(next) = stack.pop() {
        for entry in fs::read_dir(&next).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                found.push(path.strip_prefix(dir).unwrap().display().to_string());
            }
        }
    }
    found.sort();
    found
}

#[test]
fn fetch_follows_the_pointer_of_a_release_and_installs_a_signed_artifact() {
    let (private, public) = key(1);
    let bytes = artifact(APP, VERSION);
    // The pointer, the artifact, its signature.
    let (base, server) = serve(bytes.clone(), sign(&private, &bytes), 3);
    let dir = tempfile::tempdir().unwrap();

    let path = fetch(&channel(&base, &[&public]), dir.path()).unwrap();

    assert_eq!(path, dir.path().join(VERSION).join(APP));
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o755
    );
    assert_eq!(
        files(dir.path()),
        [".lock".to_string(), format!("{VERSION}/{APP}")],
        "no staging file is left behind"
    );
    let seen = server.join().unwrap();
    assert_eq!(seen[0], format!("/versions/{VERSION}"));
    assert!(seen[2].ends_with(".sig"), "{seen:?}");

    // The fetched file is what pot runs as devenv.
    let out = Command::new(&path).arg("--version").output().unwrap();
    assert_eq!(stdout(&out).trim(), "devenv 2.4.0 (fetched)");
}

#[test]
fn fetch_takes_a_downloaded_file_with_its_signature() {
    let (private, public) = key(1);
    let bytes = artifact(APP, VERSION);
    let source = tempfile::tempdir().unwrap();
    let file = offer_file(source.path(), &bytes, Some(&sign(&private, &bytes)));
    let dir = tempfile::tempdir().unwrap();

    let by_path = fetch(&channel(file.display().to_string(), &[&public]), dir.path()).unwrap();
    assert_eq!(fs::read(by_path).unwrap(), bytes);

    let other = tempfile::tempdir().unwrap();
    let url = format!("file://{}", file.display());
    let by_url = fetch(&channel(url, &[&public]), other.path()).unwrap();
    assert_eq!(fs::read(by_url).unwrap(), bytes);
}

#[test]
fn fetch_refuses_what_the_release_key_did_not_sign() {
    let (private, public) = key(1);
    let (stranger, _) = key(2);
    let bytes = artifact(APP, VERSION);
    let dir = tempfile::tempdir().unwrap();

    let source = tempfile::tempdir().unwrap();
    let unsigned = offer_file(source.path(), &bytes, None);
    let err = error(fetch(
        &channel(unsigned.display().to_string(), &[&public]),
        dir.path(),
    ));
    assert!(err.contains("reading update from"), "{err}");

    let source = tempfile::tempdir().unwrap();
    let foreign = offer_file(source.path(), &bytes, Some(&sign(&stranger, &bytes)));
    let err = error(fetch(
        &channel(foreign.display().to_string(), &[&public]),
        dir.path(),
    ));
    assert!(err.contains("not trusted"), "{err}");

    // A valid signature of other bytes: the file was changed after signing.
    let source = tempfile::tempdir().unwrap();
    let mut changed = bytes.clone();
    changed[12] ^= 1;
    let tampered = offer_file(source.path(), &changed, Some(&sign(&private, &bytes)));
    let err = error(fetch(
        &channel(tampered.display().to_string(), &[&public]),
        dir.path(),
    ));
    assert!(err.contains("does not match the file"), "{err}");

    assert_eq!(
        files(dir.path()),
        [".lock"],
        "a refused download leaves nothing to run"
    );
}

#[test]
fn fetch_refuses_another_app_another_version_and_a_wrong_fingerprint() {
    let (private, public) = key(1);
    let dir = tempfile::tempdir().unwrap();
    let offer = |bytes: Vec<u8>| {
        let source = tempfile::tempdir().unwrap();
        let file = offer_file(source.path(), &bytes, Some(&sign(&private, &bytes)));
        error(fetch(
            &channel(file.display().to_string(), &[&public]),
            dir.path(),
        ))
    };

    let err = offer(artifact("pot", VERSION));
    assert!(err.contains("it offers `pot`, not `pot-devenv`"), "{err}");

    let err = offer(artifact(APP, "0.0.1"));
    assert!(
        err.contains(&format!(
            "offers pot-devenv 0.0.1, but this pot needs {VERSION}"
        )),
        "{err}"
    );

    let err = offer(artifact_with(APP, VERSION, |manifest| {
        manifest.fingerprint = "sha256:not-the-payload".to_string();
    }));
    assert!(err.contains("fingerprint mismatch"), "{err}");

    assert_eq!(files(dir.path()), [".lock"]);
}

#[test]
fn concurrent_fetches_leave_one_whole_file() {
    let (private, public) = key(1);
    // 4 MiB in front, where a launcher is: large enough that a write takes
    // more than one call, and still an artifact that runs.
    let launcher = format!("#!/bin/sh\nexit 0\n{}", "#".repeat(4 << 20));
    let bytes = artifact_around(&launcher, APP, VERSION, |_| {});
    let source = tempfile::tempdir().unwrap();
    let file = offer_file(source.path(), &bytes, Some(&sign(&private, &bytes)));
    let dir = tempfile::tempdir().unwrap();
    let channel = channel(file.display().to_string(), &[&public]);

    let fetched: Vec<PathBuf> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..8)
            .map(|_| scope.spawn(|| fetch(&channel, dir.path()).unwrap()))
            .collect();
        workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect()
    });

    for path in &fetched {
        assert_eq!(path, &dir.path().join(VERSION).join(APP));
    }
    assert_eq!(fs::read(&fetched[0]).unwrap(), bytes);
    assert_eq!(
        files(dir.path()),
        [".lock".to_string(), format!("{VERSION}/{APP}")]
    );
}

/// cram's launcher unpacks devenv at its first run, and two first runs at once
/// fail. So the one that fetches runs the file before anybody can see it.
#[test]
fn a_fetched_devenv_has_run_once_before_any_pot_sees_it() {
    let (private, public) = key(1);
    let dir = tempfile::tempdir().unwrap();
    let source = tempfile::tempdir().unwrap();
    let target = dir.path().join(VERSION).join(APP);
    let log = source.path().join("log");
    let launcher = format!(
        "#!/bin/sh\nexec >>'{log}'\necho \"start $*\"\nif [ -e '{target}' ]; then echo late; fi\n\
         sleep 0.3\necho end\nexit 0\n",
        log = log.display(),
        target = target.display()
    );
    let bytes = artifact_around(&launcher, APP, VERSION, |_| {});
    let file = offer_file(source.path(), &bytes, Some(&sign(&private, &bytes)));
    let channel = channel(file.display().to_string(), &[&public]);
    let log_now = || fs::read_to_string(&log).unwrap_or_default();

    let seen: Vec<String> = std::thread::scope(|scope| {
        // A `pot up` that starts a little later looks for the file, not for
        // the lock.
        let late = scope.spawn(|| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            while !target.is_file() && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            log_now()
        });
        let fetches: Vec<_> = (0..4)
            .map(|_| {
                scope.spawn(|| {
                    fetch(&channel, dir.path()).unwrap();
                    log_now()
                })
            })
            .collect();
        fetches
            .into_iter()
            .chain([late])
            .map(|worker| worker.join().unwrap())
            .collect()
    });

    assert_eq!(seen, ["start --version\nend\n"; 5]);
}

#[test]
fn a_fetch_removes_the_devenv_of_older_pot_versions() {
    let (private, public) = key(1);
    let bytes = artifact(APP, VERSION);
    let source = tempfile::tempdir().unwrap();
    let file = offer_file(source.path(), &bytes, Some(&sign(&private, &bytes)));
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("0.0.1")).unwrap();
    fs::write(dir.path().join("0.0.1").join(APP), "old").unwrap();

    fetch(&channel(file.display().to_string(), &[&public]), dir.path()).unwrap();

    assert_eq!(
        files(dir.path()),
        [".lock".to_string(), format!("{VERSION}/{APP}")]
    );
}

/// An interrupted fetch leaves its 71 MB behind under a name of its own.
#[test]
fn a_fetch_removes_what_an_interrupted_one_left() {
    let (private, public) = key(1);
    let bytes = artifact(APP, VERSION);
    let source = tempfile::tempdir().unwrap();
    let file = offer_file(source.path(), &bytes, Some(&sign(&private, &bytes)));
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join(VERSION);
    fs::create_dir_all(&home).unwrap();
    fs::write(home.join(format!(".{APP}.1.new")), "half").unwrap();
    fs::write(home.join(format!(".{APP}.2.new")), "half").unwrap();

    fetch(&channel(file.display().to_string(), &[&public]), dir.path()).unwrap();

    assert_eq!(
        files(dir.path()),
        [".lock".to_string(), format!("{VERSION}/{APP}")]
    );
}

/// As when the disk is full and cram's launcher cannot unpack the closure.
#[test]
fn a_fetched_devenv_that_does_not_start_is_an_error_and_is_not_kept() {
    let (private, public) = key(1);
    let launcher = "#!/bin/sh\necho 'cram: unpacking NAR: No space left' >&2\nexit 1\n";
    let bytes = artifact_around(launcher, APP, VERSION, |_| {});
    let source = tempfile::tempdir().unwrap();
    let file = offer_file(source.path(), &bytes, Some(&sign(&private, &bytes)));
    let dir = tempfile::tempdir().unwrap();

    let err = error(fetch(
        &channel(file.display().to_string(), &[&public]),
        dir.path(),
    ));

    assert!(err.contains("the fetched devenv does not start"), "{err}");
    assert!(err.contains("No space left"), "{err}");
    assert_eq!(files(dir.path()), [".lock"]);
}

// ------------------------------------------------------------ the pot binary

/// `stack.pot(args)` on a host whose PATH holds git, the tools the fake
/// binaries call and, with `devenv`, a fake `devenv` that reports that
/// version. No `POT_DEVENV`.
fn pot_on_host(stack: &Stack, devenv: Option<&str>, args: &[&str]) -> Command {
    let bin = host_bin(stack);
    let _ = fs::remove_file(bin.join("devenv"));
    let mut cmd = stack.pot(args);
    cmd.env_remove("POT_DEVENV")
        .env_remove("POT_DEVENV_URL")
        .env_remove("POT_OFFLINE")
        .env("PATH", &bin);
    if let Some(version) = devenv {
        write_program(&bin.join("devenv"), &fs::read(&stack.devenv).unwrap());
        cmd.env("DEVENV_VERSION", version);
    }
    cmd
}

fn host_bin(stack: &Stack) -> PathBuf {
    let bin = stack.base().join("host-bin");
    if !bin.exists() {
        fs::create_dir_all(&bin).unwrap();
        for tool in ["basename", "cat", "mkdir", "git"] {
            let real = std::env::split_paths(&std::env::var_os("PATH").unwrap())
                .map(|dir| dir.join(tool))
                .find(|path| path.is_file())
                .unwrap_or_else(|| panic!("{tool} is not on PATH"));
            std::os::unix::fs::symlink(real, bin.join(tool)).unwrap();
        }
    }
    bin
}

/// Put the fake devenv where pot keeps the one it fetched for this version.
fn fetched_devenv(stack: &Stack) -> PathBuf {
    fetched_devenv_of(stack, VERSION)
}

fn fetched_devenv_of(stack: &Stack, version: &str) -> PathBuf {
    let path = stack
        .data_home()
        .join("slopkit/pot-devenv")
        .join(version)
        .join(APP);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    write_program(&path, &fs::read(&stack.devenv).unwrap());
    path
}

/// The program of the recorded `devenv … up` call.
fn devenv_of_up(stack: &Stack) -> String {
    let calls = stack.calls();
    let up = calls
        .iter()
        .find(|call| call.argv.last().map(String::as_str) == Some("up"))
        .unwrap_or_else(|| panic!("no `devenv up` in {calls:?}"));
    up.argv[0].clone()
}

#[test]
fn up_runs_the_fetched_devenv_on_a_host_without_one() {
    let stack = Stack::new();
    let fetched = fetched_devenv(&stack);

    let out = pot_on_host(&stack, None, &["up", "chat"]).output().unwrap();

    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(devenv_of_up(&stack), fetched.display().to_string());
    assert!(!stderr(&out).contains("fetching"), "{}", stderr(&out));
}

#[test]
fn a_new_devenv_on_path_comes_before_the_fetched_one() {
    let stack = Stack::new();
    fetched_devenv(&stack);

    let out = pot_on_host(&stack, Some("devenv 2.5.1 (x86_64-linux)"), &["up", "chat"])
        .output()
        .unwrap();

    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(
        devenv_of_up(&stack),
        host_bin(&stack).join("devenv").display().to_string()
    );
}

#[test]
fn an_old_devenv_on_path_is_passed_over_for_the_fetched_one() {
    let stack = Stack::new();
    let fetched = fetched_devenv(&stack);

    let out = pot_on_host(
        &stack,
        Some("devenv 1.11.2 (x86_64-linux)"),
        &["up", "chat"],
    )
    .output()
    .unwrap();

    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(devenv_of_up(&stack), fetched.display().to_string());
}

#[test]
fn pot_devenv_comes_before_path_and_the_fetched_one() {
    let stack = Stack::new();
    fetched_devenv(&stack);

    let out = pot_on_host(&stack, Some("devenv 2.5.1 (x86_64-linux)"), &["up", "chat"])
        .env("POT_DEVENV", &stack.devenv)
        .output()
        .unwrap();

    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(devenv_of_up(&stack), stack.devenv.display().to_string());
}

#[test]
fn offline_without_devenv_stops_before_any_worktree_and_names_the_download() {
    let stack = Stack::new();

    let out = pot_on_host(&stack, None, &["up", "chat", "--thread", "one"])
        .env("POT_OFFLINE", "1")
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.contains("POT_OFFLINE forbids fetching it"), "{err}");
    assert!(err.contains("pot fetch-devenv --from <file>"), "{err}");
    assert!(
        err.contains(&format!(
            "https://pot.slopkit.dev/devenv/.well-known/cram/versions/{VERSION}"
        )),
        "{err}"
    );
    assert!(stack.calls().is_empty(), "{:?}", stack.calls());
    assert!(!stack.thread_root("one").exists());
}

#[test]
fn up_announces_the_fetch_and_refuses_a_download_the_release_key_did_not_sign() {
    let stack = Stack::new();
    let bytes = artifact(APP, VERSION);
    let file = offer_file(stack.base(), &bytes, Some(&sign(&key(9).0, &bytes)));

    let out = pot_on_host(&stack, None, &["--quiet", "up", "chat"])
        .env("POT_DEVENV_URL", format!("file://{}", file.display()))
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    // The notice survives --quiet and names the size.
    assert!(
        err.contains(&format!("fetching the one for pot {VERSION} from")),
        "{err}"
    );
    assert!(err.contains("MB, once per pot version"), "{err}");
    assert!(err.contains("cannot fetch devenv"), "{err}");
    assert!(err.contains("not trusted"), "{err}");
    assert!(err.contains("pot fetch-devenv"), "{err}");
    assert!(stack.calls().is_empty(), "{:?}", stack.calls());
    assert!(
        !files(&stack.data_home())
            .iter()
            .any(|file| file.ends_with(APP)),
        "{:?}",
        files(&stack.data_home())
    );
}

#[test]
fn a_dry_run_fetches_nothing_and_names_where_devenv_will_be() {
    let stack = Stack::new();

    let out = pot_on_host(&stack, None, &["up", "chat", "--dry-run"])
        .env("POT_DEVENV_URL", "file:///nonexistent")
        .output()
        .unwrap();

    assert!(out.status.success(), "{}", stderr(&out));
    let expected = stack
        .data_home()
        .join("slopkit/pot-devenv")
        .join(VERSION)
        .join(APP);
    assert!(
        stdout(&out).contains(&format!("{} --from", expected.display())),
        "{}",
        stdout(&out)
    );
    assert!(!stderr(&out).contains("fetching"), "{}", stderr(&out));
}

#[test]
fn clean_never_fetches_devenv() {
    let stack = Stack::real();
    stack.real_thread("one", &["rig"]);
    stack.project("one", "chat");

    let out = pot_on_host(&stack, None, &["clean", "one"])
        .env("POT_DEVENV_URL", "file:///nonexistent")
        .output()
        .unwrap();

    assert!(out.status.success(), "{}", stderr(&out));
    assert!(!stderr(&out).contains("fetching"), "{}", stderr(&out));
    assert!(!stack.thread_root("one").exists());
}

/// After `pot update` the running stack was started by the pot-devenv of the
/// pot before, and this version's own is not fetched yet.
#[test]
fn a_stack_that_an_earlier_pot_started_is_still_seen_and_can_be_stopped() {
    let stack = Stack::real();
    stack.real_thread("one", &["rig"]);
    stack.project("one", "chat");
    let earlier = fetched_devenv_of(&stack, "0.0.1");

    for args in [&["clean", "one"][..], &["pull", "chat"][..]] {
        let out = pot_on_host(&stack, None, args)
            .env("PROCESSES_RUNNING", "1")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{args:?}: {}", stderr(&out));
        assert!(
            stderr(&out).contains("thread 'one' is still running"),
            "{args:?}: {}",
            stderr(&out)
        );
        assert!(stack.worktree("one", "rig").exists());
    }

    let down = pot_on_host(&stack, None, &["down", "chat", "--thread", "one"])
        .output()
        .unwrap();
    assert!(down.status.success(), "{}", stderr(&down));
    let calls = stack.calls();
    let last = &calls.last().unwrap().argv;
    assert_eq!(last[0], earlier.display().to_string());
    assert_eq!(last.last().unwrap(), "down");

    let clean = pot_on_host(&stack, None, &["clean", "one"])
        .output()
        .unwrap();
    assert!(clean.status.success(), "{}", stderr(&clean));
}

/// An update from a pot that carried its devenv leaves no devenv at all, and
/// maybe a running stack.
#[test]
fn without_a_devenv_to_ask_a_thread_that_devenv_ran_in_is_left_alone() {
    let stack = Stack::real();
    stack.real_thread("one", &["rig"]);
    stack.project("one", "chat");
    fs::create_dir_all(stack.thread_root("one").join(".pot/.devenv/state")).unwrap();

    for args in [&["clean", "one"][..], &["pull", "chat"][..]] {
        let out = pot_on_host(&stack, None, args)
            .env("POT_DEVENV_URL", "file:///nonexistent")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{args:?}: {}", stderr(&out));
        let err = stderr(&out);
        assert!(
            err.contains("cannot tell whether thread 'one' is still running"),
            "{err}"
        );
        assert!(err.contains("pot fetch-devenv"), "{err}");
        assert!(!err.contains("fetching"), "{err}");
    }

    let wrong = pot_on_host(&stack, None, &["clean", "one"])
        .env("POT_DEVENV", "/nonexistent/devenv")
        .output()
        .unwrap();
    assert_eq!(wrong.status.code(), Some(1));
    assert!(
        stderr(&wrong).contains("`/nonexistent/devenv` is not executable"),
        "{}",
        stderr(&wrong)
    );
    assert!(stack.worktree("one", "rig").exists());
}

/// devenv exits 1 both when nothing runs and when it cannot say. Only its own
/// words for the first count.
#[test]
fn a_devenv_that_fails_to_answer_does_not_mean_that_nothing_runs() {
    let stack = Stack::real();
    stack.real_thread("one", &["rig"]);
    stack.project("one", "chat");
    fs::create_dir_all(stack.thread_root("one").join(".pot/.devenv/state")).unwrap();
    let devenv = fetched_devenv(&stack);

    let repair = "fix what devenv reports, or set POT_DEVENV to a devenv that works; then \
                  `pot down chat --thread one` stops the stack if it runs";
    for (script, said, hint) in [
        // cram's launcher stops before devenv runs.
        (
            "#!/bin/sh\necho 'cram: unpacking NAR: Permission denied' >&2\nexit 1\n",
            "cram: unpacking NAR: Permission denied",
            repair,
        ),
        // devenv starts, and a stack of process-compose may well run.
        (
            "#!/bin/sh\n[ \"$1\" = --version ] && echo 'devenv 2.4.0' && exit 0\n\
             echo 'This subcommand is only supported with the native process manager' >&2\nexit 1\n",
            "only supported with the native process manager",
            "`pot down chat --thread one` stops the stack if it runs; then try again",
        ),
        ("#!/bin/sh\nkill -9 $$\n", "<no stderr>", repair),
    ] {
        write_program(&devenv, script.as_bytes());
        for args in [
            &["clean", "one"][..],
            &["clean", "one", "--force"][..],
            &["pull", "chat"][..],
        ] {
            let out = pot_on_host(&stack, None, args).output().unwrap();
            assert_eq!(out.status.code(), Some(1), "{args:?}: {}", stderr(&out));
            let err = stderr(&out);
            assert!(
                err.contains("cannot tell whether thread 'one' is still running"),
                "{args:?}: {err}"
            );
            assert!(err.contains(said), "{args:?}: {err}");
            assert!(err.contains(&format!("hint: {hint}\n")), "{args:?}: {err}");
            assert!(stack.worktree("one", "rig").exists());
        }
    }

    // The same thread, once devenv says that nothing runs.
    fetched_devenv(&stack);
    for args in [&["pull", "chat"][..], &["clean", "one"][..]] {
        let out = pot_on_host(&stack, None, args).output().unwrap();
        assert!(
            !stderr(&out).contains("cannot tell"),
            "{args:?}: {}",
            stderr(&out)
        );
    }
    assert!(!stack.thread_root("one").exists());
}

/// devenv makes `.devenv` before it locks the inputs, and links `run` and makes
/// `state` before it starts a process.
#[test]
fn a_thread_whose_stack_never_started_needs_no_answer() {
    let stack = Stack::real();
    stack.real_thread("one", &["rig"]);
    stack.project("one", "chat");
    let dot_devenv = stack.thread_root("one").join(".pot/.devenv");
    fs::create_dir_all(dot_devenv.join("gc")).unwrap();
    write_program(
        &fetched_devenv(&stack),
        b"#!/bin/sh\necho 'Failed to lock inputs' >&2\nexit 1\n",
    );
    let pot = |args: &[&str]| pot_on_host(&stack, None, args).output().unwrap();

    // The fixture has nothing to pull from, so only the check counts.
    let pull = pot(&["pull", "chat"]);
    assert!(!stderr(&pull).contains("cannot tell"), "{}", stderr(&pull));

    // A process ran, and a restart of the host removed what `run` points to.
    std::os::unix::fs::symlink("/nonexistent/devenv-0", dot_devenv.join("run")).unwrap();
    for args in [&["clean", "one"][..], &["pull", "chat"][..]] {
        let out = pot(args);
        assert_eq!(out.status.code(), Some(1), "{args:?}: {}", stderr(&out));
        assert!(
            stderr(&out).contains("cannot tell whether thread 'one' is still running"),
            "{args:?}: {}",
            stderr(&out)
        );
    }

    fs::remove_file(dot_devenv.join("run")).unwrap();
    let clean = pot(&["clean", "one"]);
    assert!(clean.status.success(), "{}", stderr(&clean));
    assert!(!stack.thread_root("one").exists());
}

/// With `profile: dev` in devenv.yaml everything of `.devenv` is in
/// `.devenv/profiles/dev`.
#[test]
fn a_stack_started_under_a_devenv_profile_counts_as_started() {
    let stack = Stack::real();
    stack.real_thread("one", &["rig"]);
    stack.project("one", "chat");
    let profile = stack
        .thread_root("one")
        .join(".pot/.devenv/profiles/dev-extra");
    fs::create_dir_all(profile.join("gc")).unwrap();
    fs::create_dir(profile.join("state")).unwrap();
    let pot = |args: &[&str]| {
        pot_on_host(&stack, None, args)
            .env("POT_DEVENV_URL", "file:///nonexistent")
            .output()
            .unwrap()
    };

    for args in [&["clean", "one", "--force"][..], &["pull", "chat"][..]] {
        let out = pot(args);
        assert_eq!(out.status.code(), Some(1), "{args:?}: {}", stderr(&out));
        assert!(
            stderr(&out).contains("cannot tell whether thread 'one' is still running"),
            "{args:?}: {}",
            stderr(&out)
        );
        assert!(stack.worktree("one", "rig").exists());
    }

    // Only the caches of an `up` that failed before it started anything.
    fs::remove_dir(profile.join("state")).unwrap();
    let clean = pot(&["clean", "one"]);
    assert!(clean.status.success(), "{}", stderr(&clean));
    assert!(!stack.thread_root("one").exists());
}

/// A file whose interpreter is missing: the error has a hint of its own.
#[test]
fn a_refusal_gives_one_hint() {
    let stack = Stack::real();
    stack.real_thread("one", &["rig"]);
    stack.project("one", "chat");
    fs::create_dir_all(stack.thread_root("one").join(".pot/.devenv/state")).unwrap();
    write_program(&fetched_devenv(&stack), b"#!/nonexistent/sh\n");

    let out = pot_on_host(&stack, None, &["clean", "one"])
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.contains("is not executable)"), "{err}");
    assert_eq!(err.matches("hint:").count(), 1, "{err}");
    assert!(stack.worktree("one", "rig").exists());
}

#[test]
fn doctor_names_the_source_of_devenv() {
    let stack = Stack::new();
    let line = |out: &std::process::Output| {
        stdout(out)
            .lines()
            .find(|line| line.contains("  devenv  "))
            .unwrap_or_else(|| panic!("no devenv line in {}", stdout(out)))
            .to_string()
    };

    let none = pot_on_host(&stack, None, &["doctor"]).output().unwrap();
    assert!(none.status.success(), "{}", stdout(&none));
    assert!(line(&none).starts_with("warn"), "{}", line(&none));
    assert!(
        line(&none).contains("`pot fetch-devenv`"),
        "{}",
        line(&none)
    );

    let offline = pot_on_host(&stack, None, &["doctor"])
        .env("POT_OFFLINE", "1")
        .output()
        .unwrap();
    assert_eq!(offline.status.code(), Some(1));
    assert!(line(&offline).starts_with("FAIL"), "{}", line(&offline));
    assert!(
        line(&offline).contains("pot fetch-devenv --from <file>"),
        "{}",
        line(&offline)
    );

    let old = pot_on_host(&stack, Some("devenv 1.11.2"), &["doctor"])
        .output()
        .unwrap();
    assert!(
        line(&old).contains("`devenv` on PATH is devenv 1.11.2, which pot does not use"),
        "{}",
        line(&old)
    );

    let on_path = pot_on_host(&stack, Some("devenv 2.5.1"), &["doctor"])
        .output()
        .unwrap();
    assert_eq!(line(&on_path), "ok    devenv        devenv 2.5.1, on PATH");

    let fetched = fetched_devenv(&stack);
    let with_fetched = pot_on_host(&stack, None, &["doctor"]).output().unwrap();
    assert_eq!(
        line(&with_fetched),
        format!(
            "ok    devenv        devenv 2.4.0 (x86_64-linux), fetched by pot ({})",
            fetched.display()
        )
    );

    let by_env = pot_on_host(&stack, None, &["doctor"])
        .env("POT_DEVENV", &stack.devenv)
        .output()
        .unwrap();
    assert_eq!(
        line(&by_env),
        format!(
            "ok    devenv        devenv 2.4.0 (x86_64-linux), POT_DEVENV ({})",
            stack.devenv.display()
        )
    );
}

#[test]
fn fetch_devenv_needs_no_stack_and_prints_what_is_already_there() {
    let stack = Stack::new();
    let fetched = fetched_devenv(&stack);
    let elsewhere = tempfile::tempdir().unwrap();

    let out = pot_on_host(&stack, Some("devenv 2.5.1"), &["fetch-devenv"])
        .current_dir(elsewhere.path())
        .output()
        .unwrap();

    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out).trim(), fetched.display().to_string());
    assert!(
        stderr(&out).contains("pot still runs devenv (on PATH), which comes first"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn fetch_devenv_says_when_it_does_not_use_from() {
    let stack = Stack::new();
    fetched_devenv(&stack);

    let out = pot_on_host(&stack, None, &["fetch-devenv", "--from", "/tmp/other"])
        .output()
        .unwrap();

    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("is already here; /tmp/other is not used"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn offline_forbids_fetch_devenv_an_address_but_not_a_file() {
    let stack = Stack::new();

    let out = pot_on_host(&stack, None, &["fetch-devenv"])
        .env("POT_OFFLINE", "1")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(
        err.contains("POT_OFFLINE forbids fetching https://"),
        "{err}"
    );

    let out = pot_on_host(&stack, None, &["fetch-devenv", "--from", "/nonexistent"])
        .env("POT_OFFLINE", "1")
        .output()
        .unwrap();
    let err = stderr(&out);
    assert!(err.contains("reading update from /nonexistent"), "{err}");
    assert!(!err.contains("POT_OFFLINE"), "{err}");
}

/// The explicit command gives the same way out as a failed `pot up`, and does
/// not claim that the host has no devenv.
#[test]
fn a_failed_fetch_devenv_names_the_way_around_a_proxy() {
    let stack = Stack::new();

    let out = pot_on_host(&stack, Some("devenv 2.5.1"), &["fetch-devenv"])
        .env("POT_DEVENV_URL", "file:///nonexistent")
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(
        err.contains("does not use HTTP_PROXY or HTTPS_PROXY"),
        "{err}"
    );
    assert!(err.contains("pot fetch-devenv --from <file>"), "{err}");
    assert!(!err.contains("this host has no devenv"), "{err}");
}

/// A pot built between two releases: nobody published its pot-devenv.
#[test]
fn an_unpublished_version_is_told_to_install_devenv() {
    let stack = Stack::new();
    let (base, server) = serve(Vec::new(), String::new(), 1);

    let out = pot_on_host(&stack, None, &["up", "chat"])
        .env("POT_DEVENV_URL", format!("{base}/none"))
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(
        err.contains(&format!("no pot-devenv is published for pot {VERSION}")),
        "{err}"
    );
    assert!(err.contains("install devenv 2.4 or newer"), "{err}");
    assert!(!err.contains("run `pot fetch-devenv`"), "{err}");
    assert_eq!(
        server.join().unwrap(),
        [format!("/none/versions/{VERSION}")]
    );
}

/// Only a missing pointer means that the version was not published. Behind a
/// pointer, a missing file is a broken release or mirror.
#[test]
fn a_release_without_its_signature_is_not_called_unpublished() {
    let stack = Stack::new();
    let (base, server) = serve(artifact(APP, VERSION), String::new(), 3);

    let out = pot_on_host(&stack, None, &["up", "chat"])
        .env("POT_DEVENV_URL", &base)
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.contains(".sig failed: HTTP 404"), "{err}");
    assert!(!err.contains("no pot-devenv is published"), "{err}");
    assert!(err.contains("run `pot fetch-devenv`"), "{err}");
    server.join().unwrap();
}
