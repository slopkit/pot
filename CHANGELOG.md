# Changelog

All notable changes to this project are documented here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Threads can belong to a Thread on a [Pile](docs/guide.md#threads-on-pile)
  server. `pot new <thread> --profile <p> --pile <Pile Thread>` checks one out
  in every repo, with the commits it already has. `pot open` opens its page,
  and `pot status --landing` adds what it waits for before it lands. These
  need Pile's command line `pile`; everything else works as before without it.
- A thread branch with the name of a Pile Thread starts from the commits the
  server has, and plain `git push` works in its worktrees from the first time.
- `pot doctor` and `pot pull` warn when a canonical clone's origin is another
  repository than `pot.toml` names, as after a move to another server, and
  print the command that fixes it.
- `pot fetch-devenv [--from <file or address>]` fetches the devenv this pot
  version was tested with ahead of the first `pot up`, or installs one from a
  downloaded file on a host without network access. `POT_OFFLINE=1` keeps pot
  from fetching, and `POT_DEVENV_URL` names a mirror.
- `pot doctor` says which devenv pot runs and where it comes from
  (`POT_DEVENV`, `PATH`, or fetched by pot), and how to get one when there is
  none.

### Changed

- The download holds pot alone: 6.4 MB instead of 117 MB. devenv is a second
  file of each release, `pot-devenv` (71 MB). pot uses `POT_DEVENV`, else a
  devenv 2.4 or newer on `PATH`, else fetches `pot-devenv` on the first
  `pot up` and keeps it in `~/.local/share/slopkit/pot-devenv`. It prints one
  line before the download. A host that has devenv never downloads it, and
  `pot update` no longer does either; the next `pot up` fetches the devenv of
  the new version when the host has none. See
  [devenv](docs/guide.md#devenv).
- `pot-devenv` holds the same devenv build as before, without its symbol tables
  and without four programs that `pot up`, `pot down`, `pot clean` and `pot ci`
  never start: devenv's own test runner, the `secretspec` command line,
  `cachix` and `nixd`. devenv still finds `cachix` and `nixd` on `PATH` and
  never starts the other two; see [devenv](docs/guide.md#devenv) for what that
  means for `cachix.push`, `devenv lsp` and scripts that call `secretspec`.
- The released `pot` program is 6.9 MB instead of 9.3 MB: it is built with
  link-time optimization and without its symbol table. Commands run as fast as
  before or faster. A panic still names file and line; a `RUST_BACKTRACE=1`
  trace of a release no longer names functions.
- `pot clean`, `pot pull` and `pot migrate` refuse a thread when the host has no
  devenv to ask whether its stack still runs and that stack has been started.
  After an update from 0.7.0 on such a host, run `pot fetch-devenv` first.
- They also refuse when devenv gives no answer, and print what it said. Until
  now every failure of `devenv processes list` counted as a stopped stack, so
  `pot clean` removed a thread whose stack ran under process-compose, or ran
  while its `devenv.yaml` did not parse. A thread whose stack never started is
  not refused.
- A devenv 2.4 or newer on `PATH` now comes before the one pot ships. Until
  now the bundled devenv always won.
- pot releases are signed with the SlopKit release key. pot refuses a
  `pot-devenv` with a missing or foreign signature, and `pot update` refuses
  such an update of pot.
- pot and the git it calls run outside cram's sandbox (bwrap or proot); only
  devenv and what it starts run inside it.

## [0.7.0] - 2026-12-25

### Added

- Each release publishes pot's docs and `--help` as one snapshot in the package
  registry (`smartass:snapshot`), which agents' `ask` tool answers from.
- Anonymous command telemetry: one `cli.command.completed` event per command,
  with the command name (never its arguments), exit code, duration, pot
  version, OS, architecture and whether it ran in CI. The first command that
  sends one prints a notice. `pot analytics [on|off]` shows or changes the
  setting; `DO_NOT_TRACK=1` and `SLOPKIT_ANALYTICS=off` also turn it off.

### Changed

- `pot clean` accepts a thread whose work is already on `origin/<ref>` even
  when the canonical clone's local ref is behind. It fetches that one ref
  (`git fetch origin <ref>`, which moves no branch and rebases no thread)
  before refusing, so a thread merged upstream no longer needs `pot pull` or
  `--force`. The stack branch is checked the same way against
  `origin/<default_branch>`.
- Telemetry HTTPS runs on rustls with the ring provider and the operating
  system's trust store (slopkit-analytics 0.3.0), read from the system CA
  bundle or `SSL_CERT_FILE`. aws-lc is no longer built, and the static binary
  is about 2.3 MB smaller.

## [0.6.3] - 2026-12-20

### Fixed

- `pot pull` no longer refuses the whole run when a thread worktree is on a
  detached HEAD, usually left behind by a release that checked out the merge
  commit or tag. A clean detached worktree whose commit is already on the
  thread's branch or on the repo's ref is switched back to the thread's branch
  before the rebase. Any other detached worktree skips its whole thread with a
  warning naming the reason, and the other threads still replay.

- `pot up` stopped with devenv's `Input <repo> does not exist so it can't be
  overridden` when a profile listed a repo its `devenv.yaml` does not declare
  as an input. pot now passes `-o` only for declared inputs, still creates the
  other repos' worktrees, and names them in its progress output.

## [0.6.2] - 2026-12-10

### Changed

- `[stack].threads_dir` defaults to `$XDG_DATA_HOME/slopkit/pot/<stack>`
  (`~/.local/share/slopkit/pot/<stack>` when `XDG_DATA_HOME` is unset)
  instead of `../<stack>.threads`. Thread roots already made beside the stack
  are still found and keep working; only new ones go to the new place. Set
  `threads_dir = "../<stack>.threads"` to keep the 0.6.0 location.

## [0.6.1] - 2026-12-10

Tagged but never published: the version bump also rewrote the vendored
`git-twig` in `Cargo.lock`, so the release build failed. 0.6.2 carries its
changes.

## [0.6.0] - 2026-12-08

### Changed

- Each thread lives in its own checkout of the stack, a thread root: a git
  worktree of the stack repo holding `pot.toml`, `profiles/`, the thread's
  repo worktrees under `repos/`, and its devenv project under `.pot/`. No
  directory holds two threads, so an agent started in one sees only that
  thread. The stack root must be a git repo for more than one thread. See
  [ADR 0002](docs/adr/0002-one-thread-per-thread-root.md).
- pot finds threads from the stack repo's worktree registry, so a checkout
  made by T3 or by plain `git worktree add` is a thread. A thread's name is
  its checkout's directory name, and `pot up` in it adopts repo worktrees
  that are already there.
- The primary checkout keeps the canonical clones and may hold one thread:
  `pot up` there switches the clones to the thread branch, `pot pull` moves
  their `ref` with `git fetch . origin/<ref>:<ref>`, and `pot clean` switches
  them back.
- Every command except `migrate`, `doctor`, `clone`, and `ci` refuses a stack
  with threads in the old `threads/<thread>` layout and names `pot migrate`.
- `pot clean` on a thread root also removes the checkout, and its stack
  branch when that is merged into `default_branch`.
- Every `git -C` call sets `GIT_CEILING_DIRECTORIES`, so a broken clone is an
  error instead of resolving to the enclosing stack repo.

### Added

- `[stack].threads_dir`, default `../<stack root name>.threads`: where new
  thread roots go. It must lie outside the primary checkout.
- `pot new <thread> [--profile <p>]` creates a thread root on
  `stack/<thread>`, with the profile's repo worktrees when given.
  `pot up --thread <t>` does the same for a thread no checkout holds yet.
- `pot migrate [--keep <thread>] [--dry-run]` moves old-layout threads into
  thread roots with `git worktree move`, keeping branch names, commits,
  uncommitted changes, and `.devenv/state`, and moves a canonical clone found
  outside the primary checkout into it.
- `pot status --all`.
- `pot doctor` reports the stack repo, `threads_dir`, and old-layout threads.

## [0.5.0] - 2026-11-29

### Changed

- pot manages thread worktrees with git directly instead of worktrunk.
  `pot up` creates and resumes them with `git worktree add`, `pot status`
  reads `git worktree list` and `git status` porcelain output, and
  `pot clean` removes them with `git worktree remove` and `git branch -D`.
  pot needs git 2.38 or newer. See
  [ADR 0001](docs/adr/0001-pot-owns-worktrees-through-git.md).
- `[stack].worktree_backend` takes `"git"` (the default) or `"twig"`.
  `"worktrunk"` still works as an alias for `"git"` and prints a deprecation
  warning; it will be removed at 1.0.
- A thread branch whose work is already on the repo's ref counts as merged,
  including after a squash or rebase merge, so `pot clean` removes it
  without `--force`. `ahead` counts only the commits whose work is not on
  the ref yet, and shows 0 for a merged branch.
- `pot clean` prunes a registered worktree whose directory is gone instead
  of refusing it, and keeps that worktree's branch.
- The seed copy (`copy_ignored_from`) is pot's own. It copies from
  `threads/<seed>/<repo>`, which must be a registered worktree of the same
  clone, and narrows the copy with the seed's `.worktreeinclude`. It
  reflinks where the filesystem supports it, keeps existing files, recreates
  symlinks, keeps modification times, and never writes through a symlinked
  destination folder. Folders of other version control systems and worktrees
  nested in the seed are never copied.
- git-twig 0.6.0 is linked into pot and runs as `pot __twig`, so the twig
  backend needs no separate install.
- Linux and WSL2 are supported; macOS should work but is untested.

### Added

- `[profiles.<name>] copy_exclude = [...]`: gitignore patterns the seed copy
  never copies, in every repo of the profile. It is an error without
  `copy_ignored_from`.
- `pot doctor` fails on a git older than 2.38 and warns about a leftover
  `.pot/worktrunk.toml`.

### Removed

- worktrunk is no longer used or bundled. The cram artifact carries `pot`
  and devenv; `POT_WT` is gone.
- The separate `git-twig` executable is no longer bundled or probed by
  `pot doctor`.

## [0.4.0] - 2026-11-28

### Added

- `pot pull` moves canonical refs to their origins and replays the threads
  that use them. `pot pull <profile>`, `pot pull <profile> <repo>`, and
  `pot pull --all` fetch `origin/<ref>` and fast-forward each selected clone,
  then rebase every thread worktree whose profile lists a selected repo.
  `pot pull` with no argument opens a numbered checklist. It refuses a dirty
  canonical clone, a clone on another branch, a local ref with commits not on
  its origin, a running thread, a worktree already mid-rebase, and a dirty
  worktree, instead of resetting or autostashing them; the run stops at the
  first such state and keeps the pins it already moved. `--dry-run` prints
  the git commands and moves nothing. `pull` uses git only, so it does not
  need worktrunk.

- The cram artifact now carries git-twig 0.5.0 next to `pot`, devenv, and
  worktrunk, so `worktree_backend = "twig"` works from the released binary
  without a separate install. `pot doctor` names the artifact when the bundled
  `git-twig` is missing.
- `[stack].worktree_backend = "twig"` creates thread worktrees with git-twig
  instead of worktrunk. Twig shares unchanged tracked files with a nearby
  checkout through CoW. Worktrunk still checks, lists, and removes the
  worktrees, so `status`, `clean`, and branch cleanup are unchanged. The
  default remains `worktrunk`; `POT_TWIG` overrides the executable and
  `pot doctor` checks it when the backend is enabled.
- `[profiles.<name>] copy_ignored_from = "<thread>"` seeds new threads with
  another thread's gitignored files (build caches, `node_modules`, `.env`)
  using `wt step copy-ignored`, after the worktrees exist and before devenv
  starts. Worktrunk reflinks per file on APFS, btrfs, and XFS, so an 11.6 GB
  copy costs no extra disk. A missing seed worktree or a failed copy is a
  warning; the thread still starts. `pot up --dry-run` prints the copy
  commands.
- `tests/bench.sh` measures a thread's cost against a real stack: plan, clone,
  worktree, the plain-git control, copy from a seed thread, clean, and — with
  `--full` — time to ready, resume, and residency. Results are in
  `docs/benchmark.md`.

## [0.3.1] - 2026-11-18

### Fixed

- `pot up`, `pot status`, and `pot clean` check the `wt list --format=json`
  schema before reading it. Schema 1 (the old bare array) and a newer schema
  now stop with a hint naming the fix instead of a failed or partial parse.

## [0.3.0] - 2026-11-15

The released artifact is now self-contained apart from `git` and Nix.

### Added

- The cram artifact (`.#cram`, packed by `cram.toml`) bundles devenv 2.4 or newer and worktrunk (`wt`) next to `pot`. Installing the one binary no longer needs a separate `nix profile add`.
- The artifact runs without a host Nix. devenv 2.4 embeds `libnix` and opens the store in process; on a host with no `/nix/store`, cram binds its private store as a writable `/nix/store` and sets `NIX_REMOTE=local` with the sandbox off. `git` is the only remaining host tool.
- `pot doctor` and the missing-tool errors name the artifact when `pot` runs from one (`CRAM_SELF`), instead of suggesting a Nix profile install.

### Changed

- The Rust minimum is 1.99; `rust-toolchain.toml` pins 1.99.1.
- `pot doctor` no longer checks for the `nix` executable or flake support: devenv 2.4 embeds Nix and opens the store in process.
- A `pot` built with `nix build .#pot` still uses the `devenv` and `wt` on `PATH`; only the cram artifact carries them.


## [0.2.0] - 2026-11-15

`pot` is now licensed under EUPL-1.2.

### Added

- Per-thread devenv projects under `.pot/threads/<thread>`. Each thread has
  its own process manager, ports, `.devenv` state, and `devenv.lock`, so two
  threads of one profile can run at the same time. `pot down <profile>
  --thread <t>` stops one thread.
- `pot status` prints a `THREAD` column and adds `thread` to every `--json`
  row. With no argument, it reports the thread containing the current
  directory, or every thread from the stack root.
- `pot doctor`, a read-only host and stack check. It reports `pot.toml`,
  `git`, `wt`, `devenv`, nix, flakes, profile directories, and canonical
  clones, and names the command that fixes each failure. `--json` prints the
  same report.
- `pot clone <profile>`, which creates missing `repos/<name>` checkouts with
  `git clone <url> <path>`. `--dry-run` prints the git commands.
- `pot up` and `pot ci` create a missing canonical clone before they need it,
  so a fresh stack needs one command.
- Progress on stderr while pot works: a phase line and spinner on a terminal;
  through a pipe, one line per action, the exact command, and a
  `pot: still running (15s)` heartbeat during a long child. `--quiet` or
  `POT_QUIET=1` silences it, `POT_NO_TUI=1` keeps the plain log on a terminal,
  and a piped devenv child gets `DEVENV_TUI=false` when you did not set it.
- `pot up` refuses a missing profile directory or `devenv.nix` before writing
  any worktree.
- `pot clean` refuses a thread whose devenv process manager is still running,
  and removes the per-thread project directory with the worktrees.
- Manifest validation: repo and profile names, relative `clone` and
  `devenv_dir` paths, non-empty profiles, duplicate repo entries, empty
  values, and unknown keys are errors. Malformed TOML exits 2.
- CLI help for every command, argument, and flag.
- `pot doctor` requires devenv 2.4 or newer, the first version with
  `--from`.

### Changed

- `pot up` runs `devenv --from path:<profile> -o <repo> path:<worktree> … up`
  from the thread project directory instead of running in the profile
  directory.
- `pot down` runs `devenv --from path:<profile> down` in the thread project
  directory. `--thread` now selects a thread instead of being ignored, and
  without it pot stops the thread containing the current directory, then
  falls back to the profile name.
- `pot status --json` rows include `thread`. This changes the JSON shape.
- Worktree paths passed to worktrunk are literal, not `{{ repo }}`
  templates. A `clone` path whose directory name differs from the manifest
  repo name now gets the planned worktree path.
- `wt remove` uses `--foreground` and `--no-hooks`.
- `pot clean` refuses branches with commits not on the default branch until
  `--force` is set.
- `pot clean` accepts a detached worktree by passing its path to
  `wt remove`.
- `pot up` verifies the path in the `wt switch` JSON and fails when worktrunk
  puts the worktree somewhere else.
- Removed unused `assert_cmd` and `predicates` dev-dependencies.

### Fixed

- `pot clean` no longer deletes unmerged commits without `--force`.
- The published 0.1.0 artifact predated `pot clone`, `pot doctor`, progress,
  and `--quiet`; 0.2.0 is built from the current CLI.
- The `wt switch` JSON parser reads the current top-level `path` field and
  keeps the old nested shape as a fallback.
- `pot status` no longer loses the thread name in JSON output.
- Manifest parse errors exit 2 with the file name.

[0.7.0]: https://gitlab.techtailors.net/slopkit/pot/-/compare/pot-v0.6.3...pot-v0.7.0
[0.6.3]: https://gitlab.techtailors.net/slopkit/pot/-/compare/pot-v0.6.2...pot-v0.6.3
[0.6.2]: https://gitlab.techtailors.net/slopkit/pot/-/compare/pot-v0.6.0...pot-v0.6.2
[0.6.1]: https://gitlab.techtailors.net/slopkit/pot/-/compare/pot-v0.6.0...pot-v0.6.1
[0.6.0]: https://gitlab.techtailors.net/slopkit/pot/-/compare/pot-v0.5.0...pot-v0.6.0
[0.5.0]: https://gitlab.techtailors.net/slopkit/pot/-/compare/pot-v0.4.0...pot-v0.5.0
[0.4.0]: https://gitlab.techtailors.net/slopkit/pot/-/compare/pot-v0.3.1...pot-v0.4.0
[0.3.1]: https://gitlab.techtailors.net/slopkit/pot/-/compare/pot-v0.2.0...pot-v0.3.1
[0.3.0]: https://gitlab.techtailors.net/slopkit/pot/-/compare/pot-v0.2.0...pot-v0.3.0
[0.2.0]: https://gitlab.techtailors.net/slopkit/pot/-/compare/pot-v0.1.0...pot-v0.2.0
