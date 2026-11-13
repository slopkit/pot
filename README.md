# pot

Holds a stack of repositories, cooks it into a running dev environment.

`pot` is the thin layer above two tools that already do the hard parts:

| Layer | Owner |
|---|---|
| repo set, refs, ports, locks, processes | devenv |
| worktrees, per-repo status, caches, cleanup | worktrunk (`wt`) |
| manifest, thread layout, override assembly | pot |

pot writes no git plumbing and evaluates no Nix. It reads a manifest, creates
one worktree per repo for the current task ("thread"), and runs devenv with an
input override per worktree. The only git command it runs is `git clone` for a
canonical checkout that does not exist yet.

pot also never installs Nix, edits `~/.config/nix`, or repairs a store. Setup is
explicit. `pot doctor` tells you which layer is missing and the command that
fixes it.

## Quickstart

Prerequisites on the host: `git`, Nix with flakes, `devenv`, and worktrunk.
The [Setup](#setup) section has the exact commands for a fresh Linux VM.

```sh
nix build .#default && ./result/bin/pot --version

# From a stack root:
pot doctor
pot up <profile>
```

`pot doctor` is read-only and names the first thing that would stop `pot up`.
`pot up` clones any missing `repos/<name>` checkouts from `pot.toml`, creates
the thread worktrees, and hands the terminal to devenv.

## Setup

This is the path that works on a fresh Linux host without systemd. It is also
safe on a machine that already has a working Nix.

### 1. Nix with flakes

Use the upstream installer in single-user mode when there is no systemd or you
do not want a daemon:

```sh
curl -L -o /tmp/install-nix https://nixos.org/nix/install
sh /tmp/install-nix --no-daemon --yes
. "$HOME/.nix-profile/etc/profile.d/nix.sh"
```

Add these to `~/.config/nix/nix.conf` (not to a stack, and not via pot):

```ini
experimental-features = nix-command flakes

# Large devenv shells fetch many paths at once. A lower concurrency avoids
# cache throttling, and a zero negative-cache TTL stops a transient 404 from
# making a real path look permanently unsubstitutable.
max-substitution-jobs = 4
narinfo-cache-negative-ttl = 0

extra-substituters = https://devenv.cachix.org
extra-trusted-public-keys = devenv.cachix.org-1:w1cLUi8dv3hnoSPGAuibQv+f9TZLr6cv/Hm9XgU50cw=
```

On a host whose `/nix/store` is a read-only mount, Nix itself may need
`--no-sandbox` or a writable store. pot does not change those settings.

### 2. devenv and worktrunk

Install both from nixpkgs. This pins devenv to the same 2.4.x line the stacks
use and avoids the extra upstream flake inputs pulled by
`install.devenv.sh/latest`:

```sh
nix profile add nixpkgs#devenv nixpkgs#worktrunk
devenv --version
wt --version
```

Make sure `~/.nix-profile/bin` is on `PATH`. For bash:

```sh
export PATH="$HOME/.nix-profile/bin:$PATH"
```

pot does not edit your shell startup files. Add the line yourself if your shell
does not already source the Nix profile.

### 3. pot

From a pot checkout:

```sh
nix build .#default
install -Dm755 result/bin/pot ~/.local/bin/pot
pot --version
```

`~/.local/bin` is usually already on `PATH`. The flake also exposes
`packages.static`, a static musl build used by the release artifact.

### Prebuilt binary

Releases publish the static build as a cram artifact. The artifact carries its
own closed store payload, so it does not need the host glibc or libgcc:

```sh
curl -fsSL -o pot \
  "https://gitlab.techtailors.net/api/v4/projects/666/packages/generic/pot/0.1.0/pot-linux-amd64"
chmod +x pot && ./pot --version
```

cram presents its private store through `bwrap`, then `proot`. On hosts where
`bwrap` cannot create user namespaces, the launcher falls back to `proot`
automatically. To force it:

```sh
CRAM_MECHANISM=proot ./pot --version
```

If an artifact from an older release fails with a missing `libgcc_s.so.1` or
`glibc`, its payload was dynamic. Use the current static artifact or build from
source with `nix build .#default`.

## First run

Run from the stack root (the directory containing `pot.toml`):

```sh
pot doctor
```

A healthy report looks like this:

```text
ok    pot         0.1.0 at /home/me/stack
ok    manifest    1 profile(s), 3 repo(s) in /home/me/stack/pot.toml
ok    git         git version 2.56.0
ok    wt          0.81.0
ok    devenv      2.4.0 (x86_64-linux)
ok    nix         nix (Nix) 2.35.6
ok    nix flakes  enabled (nix-command flakes)
ok    profile agency  /home/me/stack/profiles/agency
ok    repo rig       /home/me/stack/repos/rig
ok    repo agency    /home/me/stack/repos/agency
ok    repo ui        /home/me/stack/repos/ui

pot doctor: 11 checks passed
```

A missing clone is a failed check with the fixing command:

```text
FAIL  repo ui       /home/me/stack/repos/ui is not a git checkout; run `pot clone agency` (or `pot up agency`)
```

Then start the stack:

```sh
pot up agency
```

The first run is allowed to be slow: devenv evaluates the profile and builds
its shell. pot shows the phase, the repo, and the elapsed time while that
happens. If you run it from a pipe or capture stderr, the same progress is a
plain line-by-line log instead of the animated line.

To use another workspace:

```sh
pot up agency --thread t2
```

## Progress and logs

- Progress and warnings go to **stderr**. stdout carries results: the status
  table, `--json`, `--dry-run` command lists, the `pot doctor` report, and the
  `repo -> path` line when a worktree is ready.
- On a TTY, pot prints a phase line (`▸ [2/4] repo rig`), then a small
  spinner for the current action and elapsed time
  (`⠹ creating stack/agency · 12.4s`).
- Through a pipe (agents, CI, `2>build.log`), pot prints one line per action
  plus the exact command (`pot: repo rig: creating stack/agency`), then
  `pot: ok in 0.4s` when the action finishes, and a
  `pot: still running (15s)` heartbeat while a long child runs.
- `--quiet` or `POT_QUIET=1` suppresses progress; errors still print.
- `POT_NO_TUI=1` keeps the plain log on a TTY.
- `NO_COLOR=1` removes colour without changing the layout.
- When stdout is a pipe and `DEVENV_TUI` is unset, pot sets
  `DEVENV_TUI=false` for the foreground `devenv` child, so a CI log does not
  contain terminal control codes.

The old `repo -> path` line keeps its place on stdout when a worktree is
ready, so existing scripts keep working.

## Helpful overrides

| Variable | Default | Use |
|---|---|---|
| `POT_ROOT` | walk up for `pot.toml` | point at a stack outside the current directory |
| `POT_WT` | `wt` | worktrunk executable |
| `POT_DEVENV` | `devenv` | devenv executable |
| `POT_GIT` | `git` | git executable used for missing canonical clones |
| `POT_QUIET` | unset | suppress progress (`1`) |
| `POT_NO_TUI` | unset | plain logs even on a TTY (`1`) |

## Manifest

`pot.toml` at the stack root:

```toml
[stack]
default_branch = "main"

[repos.rig]
url = "git@gitlab.techtailors.net:slopkit/rig.git"
clone = "repos/rig"
ref = "main"

[repos.ui]
url = "git@gitlab.techtailors.net:slopkit/ui.git"

[profiles.chat]
repos = ["rig", "ui"]
devenv_dir = "profiles/chat"
```

Defaults: `clone` is `repos/<name>`, `ref` is `[stack].default_branch`,
`devenv_dir` is `profiles/<profile>`.

The profile directory holds the devenv project that composes the stack. Its
`devenv.yaml` declares one input per repo and imports them:

```yaml
inputs:
  nixpkgs:
    url: github:cachix/devenv-nixpkgs/rolling
  rig:
    url: path:../../repos/rig
    flake: false
  ui:
    url: path:../../repos/ui
    flake: false

imports:
  - rig
  - ui
```

## Usage

```sh
pot up <profile> [--thread <t>] [--branch <b>] [--base <ref>] [--dry-run]
pot down <profile> [--thread <t>]
pot status [<thread>] [--json]
pot clean <thread> [--dry-run] [--force]
pot clone <profile> [--dry-run]
pot doctor [--json]
pot ci <profile>
pot ls
```

| Command | Does |
|---|---|
| `up <profile>` | clone missing canonical repos, create or reuse each repo's worktree for the thread, then `devenv up` with one override per worktree |
| `down <profile>` | run `devenv down` in the profile directory; worktrees stay |
| `status [<thread>]` | print `REPO BRANCH STATE AHEAD PATH` per row, for one thread or all of them; `--json` prints one JSON array of rows |
| `clean <thread>` | remove the thread's worktrees and branches, then `threads/<thread>`; refuses dirty worktrees and directories with no worktrunk row unless `--force`; `--dry-run` prints the commands and changes nothing |
| `clone <profile>` | create any missing `repos/<name>` checkouts from the manifest URLs; `--dry-run` prints the git commands |
| `doctor` | check `pot.toml`, `git`, `wt`, `devenv`, `nix`, profile directories, and canonical clones; `--json` emits the same checks |
| `ci <profile>` | run `devenv test` in the profile directory against canonical refs |
| `ls` | print `profiles:` with each profile's repos, then `threads:` with each thread's materialized repo count |

`state` and `ahead` in `pot status` come from worktrunk: dirty means
uncommitted changes, `↑N` means commits ahead of upstream.

## Layout

```
pot.toml
profiles/<profile>/          devenv.nix, devenv.yaml
repos/<name>/                canonical clone per repo
threads/<thread>/<repo>/     worktree per repo, one branch across all
.pot/                        worktrunk config (hermetic; never the user's)
```

## Troubleshooting

| Symptom | Fix |
|---|---|
| `no pot.toml at ...` | run from the stack root, or set `POT_ROOT` to the directory containing `pot.toml` |
| `unknown profile` / `unknown repo` / `unknown thread` | `pot ls` lists what exists; `pot.toml` names the rest |
| `repo 'x' has no canonical clone` | `pot clone <profile>` (or just `pot up <profile>`, which clones it) |
| `devenv` or `wt` not found | `nix profile add nixpkgs#devenv nixpkgs#worktrunk`, then check `PATH`; or set `POT_DEVENV` / `POT_WT` |
| `path ... is required, but there is no substituter` | lower `max-substitution-jobs` and set `narinfo-cache-negative-ttl = 0`; retry. A single path can be restored with `nix-store --realise <path>` |
| `database disk image is malformed` after an interrupted Nix install | remove `~/.cache/nix/binary-cache-v8.sqlite*` and retry; Nix rebuilds the cache DB |
| `install.devenv.sh` fails while evaluating its flake | install `nixpkgs#devenv` instead; it is the same 2.4.x line without the extra inputs |
| `No process manager is running` from `devenv processes list` | start the stack first with `pot up <profile>`; `devenv processes list` only reads a running manager |
| `devenv` draws no TUI in a pipe or CI | `DEVENV_TUI=false` |
| artifact exits with `libgcc_s.so.1: cannot open shared object file` | old dynamic artifact; use the static release or `nix build .#default` |
| artifact reports an empty private store after an interrupted run | remove `~/.local/share/cram/store` and run the artifact again; cram re-extracts its payload |

pot reports these errors with the failing command and the child's stderr tail.
It never retries or mutates Nix on its own.

## Development

```sh
devenv shell        # rust, wt, devenv, curl, jq
cargo test          # unit + integration (fake wt/devenv/git)
bash tests/e2e.sh   # real wt + real devenv, throwaway stack in /tmp
```

A first e2e run builds a devenv shell. The script waits up to 600s for the two
HTTP processes; override it on an unusually slow host:

```sh
E2E_TIMEOUT=900 bash tests/e2e.sh
```

`devenv shell` provisions the toolchain from `devenv.nix`; `flake.nix` provides
the same toolchain for `nix build`. `nix build .#static` builds the musl binary
that cram packs.

## Test seams

1. `tests/manifest.rs` — manifest parsing and profile resolution.
2. `tests/plan.rs` — pure argv assembly, exact vectors.
3. `tests/{up,status,clean,ci,ls}.rs` — CLI behaviour against fake `wt`,
   `devenv`, and `git` scripts that record argv.
4. `tests/clone.rs` — missing canonical clones are created before worktrees.
5. `tests/doctor.rs` — host and stack checks, including missing clones.
6. `tests/e2e.sh` — two throwaway repos, real worktrunk, real devenv,
   `pot up` → HTTP checks → `pot status` → `pot clean`.

## More

- `CHANGELOG.md` — user-visible changes.
- `docs/superpowers/specs/2026-10-27-pot-stack-orchestrator.md` — design.
- `docs/superpowers/plans/2026-10-27-pot-stack-orchestrator.md` — build plan.
