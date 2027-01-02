---
status: proposed
---
# The download is pot alone; devenv is a second app that pot fetches

The pot download was 117 MB, of which pot is 3 MB: the rest is devenv with the 90 store paths of its closure, carried so that a host without Nix or devenv can run a stack. Most hosts that run pot already have devenv, and every `pot update` downloaded all of it again. We now release two cram apps with one version. `pot` is the static binary alone, 6 MB, and cram runs it in place, with no bwrap or proot around pot and the git it calls. `pot-devenv` is devenv with the part of its closure that pot's commands use, 71 MB. pot uses `POT_DEVENV`, then a devenv 2.4 or newer on `PATH`, then the pot-devenv of its own version in its data directory, and fetches that one on the first `pot up` of a host that has none.

pot fetches through cram's library (`cram_core::update::offered`), the check a cram app runs on its own update: pointer, fingerprint, every NAR hash, and a signature by the release key. pot has no download or verification code of its own. Because pot now runs a file it fetched, pot releases are signed from this change on.

## Considered Options

- **Keep one download and only trim devenv's closure.** Done as well, in `devenvForPot`; it makes `pot-devenv` smaller. It cannot bring the download under 10 MB: devenv's own binary is 47 MB compressed.
- **Let pot's launcher fetch it.** The launcher already fetches updates, but only of the app it carries: it refuses a file with another name and writes over itself. cram has no "fetch another app of this release" command. With one (`$CRAM_SELF fetch pot-devenv --version <v> -o <file>`), pot could drop the cram-core dependency, which costs 0.4 MB of the download.
- **Make a `pot-devenv` stub from the launcher's bytes and let it update itself.** Needs a hand-written archive writer in pot, and cram's update writes a temporary file with a fixed name, so two pot processes would write the same file.
- **`curl` and `ssh-keygen -Y verify`.** The documented way to check a cram download without cram, but both become requirements of every host, and the checksums of the payload would be pot's own code.
- **Require devenv on the host.** Breaks the promise that a host needs only git: devenv needs Nix, and the fetched one brings its own.
- **A version of its own for `pot-devenv`,** so that an update of pot does not fetch devenv again. Saves downloads, but a pot release would then be tested with whatever devenv a host fetched earlier, and the release needs a second tag and bump. Left for later.

## Consequences

- The first `pot up` on a host without devenv downloads 71 MB after the install, instead of with it. pot says so in one line before it starts. A host without network access, or behind a proxy (cram's client does not use one), needs `pot fetch-devenv --from <file>`.
- A stack can now run on a host where pot finds no devenv: after `pot update`, before the next `pot up`. `down`, `clean`, `pull` and `migrate` then use the pot-devenv of the version before, and the last three refuse when they cannot tell.
- A devenv on `PATH` now comes before the one pot ships, when it is 2.4 or newer. Until now the bundled one always won. `pot doctor` names the one in use.
- pot checks the version of the devenv on `PATH` with `devenv --version` on each `up`, `down` and `ci`.
- A release publishes `pot-devenv` before `pot`. Its pointers live below `public/devenv/.well-known/cram` in the website project, because a pointer's path has no app name.
- pot depends on `cram-core`, a git dependency like `slopkit-analytics`. It brings SQLite and zstd into the build, though not into the binary, except for zstd's decoder.
- `.#cram`, pot and devenv in one tree, still builds. Nothing packs it.
