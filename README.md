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

Each thread gets its own devenv project under `.pot/threads/<thread>`. The
profile stays shared; the process manager, ports, and `.devenv` state do not.
Two threads of the same profile can run at the same time.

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

`pot doctor` is read-only and names each missing layer with the command that fixes it.
`pot up` clones any missing `repos/<name>` checkouts from `pot.toml`, creates
the thread worktrees, and hands the terminal to devenv.

A three-repo demo lives at
[demos/stack](https://gitlab.techtailors.net/slopkit/demos/stack): a Rust API,
an Astro web app, and a React package. Clone it and run `pot up demo`.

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

Install both from nixpkgs. pot needs devenv 2.4 or newer for per-thread
projects (`--from`), and this pins the same 2.4.x line the stacks use. It also
avoids the extra upstream flake inputs pulled by `install.devenv.sh/latest`:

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

Without a checkout:

```sh
nix run git+https://gitlab.techtailors.net/slopkit/pot -- --version
cargo install --locked --git https://gitlab.techtailors.net/slopkit/pot
```

### Prebuilt binary

Releases publish the static build as a cram artifact. The artifact carries its
own closed store payload, so it does not need the host glibc or libgcc:

```sh
curl -fsSL -o pot \
  "https://gitlab.techtailors.net/api/v4/projects/slopkit%2Fpot/packages/generic/pot/0.2.0/pot-linux-amd64"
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
ok    pot          0.2.0 at /home/me/stack
ok    manifest     1 profile(s), 2 repo(s) in /home/me/stack/pot.toml
ok    git          git version 2.56.0
ok    wt           0.81.0
ok    devenv       2.4.0 (x86_64-linux)
ok    nix          nix (Nix) 2.35.6
ok    nix flakes   enabled (nix-command flakes)
ok    profile chat /home/me/stack/profiles/chat
ok    repo api     /home/me/stack/repos/api
ok    repo web     /home/me/stack/repos/web

pot doctor: 10 checks passed
```

A missing clone is a failed check with the fixing command:

```text
FAIL  repo web     /home/me/stack/repos/web is not a git checkout; run `pot clone chat` (or `pot up chat`)
```

Then start the stack:

```sh
pot up chat
```

The first run is allowed to be slow: devenv evaluates the profile and builds
its shell. pot shows the phase, the repo, and the elapsed time while that
happens. If you run it from a pipe or capture stderr, the same progress is a
plain line-by-line log instead of the animated line.

To use another workspace:

```sh
pot up chat --thread t2
```

Each thread has its own project, so the two can run at the same time. From
inside a worktree, `pot status` reports that thread without an argument:

```sh
cd threads/t2/web
pot status
```

## Progress and logs

- Progress and warnings go to **stderr**. stdout carries results: the status
  table, `--json`, `--dry-run` command lists, the `pot doctor` report, and the
  `repo -> path` line when a worktree is ready.
- On a TTY, pot prints a phase line (`▸ [2/4] repo api`), then a small
  spinner for the current action and elapsed time
  (`⠹ creating stack/chat · 12.4s`).
- Through a pipe (agents, CI, `2>build.log`), pot prints one line per action
  plus the exact command (`pot: repo api: creating stack/chat`), then
  `pot: ok in 0.4s` when the action finishes, and a
  `pot: still running (15s)` heartbeat while a long child runs.
- `--quiet` or `POT_QUIET=1` suppresses progress; errors still print.
- `POT_NO_TUI=1` keeps the plain log on a TTY.
- `NO_COLOR=1` removes colour without changing the layout.
- When stdout is a pipe and `DEVENV_TUI` is unset, pot sets
  `DEVENV_TUI=false` for the foreground `devenv` child, so a CI log does not
  contain terminal control codes.

`pot up` prints `repo -> path` on stdout when a worktree is ready.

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

[repos.api]
url = "git@example.com:api.git"
clone = "repos/api"
ref = "main"

[repos.web]
url = "git@example.com:web.git"

[profiles.chat]
repos = ["api", "web"]
devenv_dir = "profiles/chat"
```

Defaults: `clone` is `repos/<name>`, `ref` is `[stack].default_branch`,
`devenv_dir` is `profiles/<profile>`.

Repo and profile names may contain letters, digits, `.`, `_`, and `-`, and
may not start with a dot. `clone` and `devenv_dir` are relative to the stack
root and may not contain `..`. A profile must list at least one repo and may
not list one twice. Unknown keys are errors, so a typo such as `branch =`
instead of `ref =` fails instead of being ignored.

The profile directory holds the devenv project that composes the stack. Its
`devenv.yaml` declares one input per repo and imports them:

```yaml
inputs:
  nixpkgs:
    url: github:cachix/devenv-nixpkgs/rolling
  api:
    url: path:../../repos/api
    flake: false
  web:
    url: path:../../repos/web
    flake: false

imports:
  - api
  - web
```

`pot up` runs devenv with `--from path:<profile>` from the thread's project
directory and overrides every repo input with that thread's worktree. The
relative `path:` values above are the canonical inputs used by `pot ci` and
`pot doctor`. Any other relative input in a profile resolves against the
thread project directory, so use an absolute path for a local input outside
the repo set.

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
| `up <profile>` | clone missing canonical repos, create or reuse each repo's worktree for the thread, then run `devenv up` in `.pot/threads/<thread>` with one override per worktree |
| `down <profile>` | run `devenv down` in the thread's project directory; worktrees stay. `--thread` picks the thread; default is the thread containing the current directory, else the profile name |
| `status [<thread>]` | print `THREAD REPO BRANCH STATE AHEAD PATH` per row; with no argument, the thread containing the current directory, else every thread; `--json` prints one array of rows with `thread` |
| `clean <thread>` | remove the thread's worktrees, branches, `threads/<thread>`, and `.pot/threads/<thread>`; refuses dirty worktrees, commits not on the default branch, a running stack, and directories with no worktrunk row unless `--force`; `--dry-run` prints the commands and changes nothing |
| `clone <profile>` | create any missing `repos/<name>` checkouts from the manifest URLs; `--dry-run` prints the git commands |
| `doctor` | check `pot.toml`, `git`, `wt`, `devenv` 2.4 or newer, `nix`, profile directories, and canonical clones; `--json` emits the same checks |
| `ci <profile>` | run `devenv test` in the profile directory against canonical refs |
| `ls` | print `profiles:` with each profile's repos, then `threads:` with each thread's materialized repo count |

`state` and `ahead` in `pot status` come from worktrunk: dirty means
uncommitted changes, `↑N` means commits ahead of the default branch.

## Layout

```
pot.toml
profiles/<profile>/          devenv.nix, devenv.yaml
repos/<name>/                canonical clone per repo
threads/<thread>/<repo>/     worktree per repo, one branch across all
.pot/threads/<thread>/       per-thread devenv project and .devenv state
.pot/threads/<thread>/profile  profile name used by pot clean
```

pot sets `WORKTRUNK_CONFIG_PATH` to `.pot/worktrunk.toml` for every `wt`
call, so the user's worktrunk config cannot change pot's behaviour. The file
does not need to exist.

## Troubleshooting

| Symptom | Fix |
|---|---|
| `no pot.toml at ...` | run from the stack root, or set `POT_ROOT` to the directory containing `pot.toml` |
| `unknown profile` / `unknown repo` / `unknown thread` | `pot ls` lists what exists; `pot.toml` names the rest |
| `repo 'x' has no canonical clone` | `pot clone <profile>` (or just `pot up <profile>`, which clones it) |
| `devenv` or `wt` not found | `nix profile add nixpkgs#devenv nixpkgs#worktrunk`, then check `PATH`; or set `POT_DEVENV` / `POT_WT` |
| `pot needs devenv 2.4 or newer` | upgrade devenv; per-thread projects use `devenv --from` |
| `thread 'x' is still running` from `pot clean` | `pot down <profile> --thread x`, then `pot clean x` |
| `thread 'x' has commits not on the default branch` | push or merge them first, or `pot clean x --force` to delete them |
| `thread 'x' has no devenv project` | `pot up <profile> --thread x` |
| `profile ... directory is missing` or `has no devenv.nix` | create the profile's `devenv.nix` and `devenv.yaml`; `pot doctor` names the path |
| `repo name ... must contain only` / `clone must be a relative path` | fix the named value in `pot.toml` |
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

1. `tests/manifest.rs` — manifest parsing, defaults, and validation.
2. `tests/plan.rs` — pure argv assembly, exact vectors.
3. `tests/{up,status,clean,ci,ls}.rs` — CLI behaviour against fake `wt`,
   `devenv`, and `git` scripts that record argv.
4. `tests/clone.rs` — missing canonical clones are created before worktrees.
5. `tests/doctor.rs` — host and stack checks, including missing clones and
   an old devenv.
6. `tests/e2e.sh` — two throwaway repos, real worktrunk, real devenv, and a
   per-thread project: `pot up` → HTTP checks → `pot status` → `pot down` →
   `pot clean`.

## More

- `CHANGELOG.md` — user-visible changes.
- `docs/design.md` — design and subprocess contracts.

## License

EUPL-1.2. See [LICENSE](LICENSE).
