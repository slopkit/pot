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
input override per worktree.

## Install

### From source

```sh
nix build .#default && ./result/bin/pot --version
```

### Prebuilt binary

The build publishes a single binary per release. The direct download needs a
host that can run the artifact as-is:

```sh
curl -fsSL -o pot \
  "https://gitlab.techtailors.net/api/v4/projects/666/packages/generic/pot/0.1.0/pot-linux-amd64"
chmod +x pot && ./pot --version
```

The artifact is not a closed closure. It carries the app path only, so the
dynamic loader and glibc still come from the host `/nix/store`. On a machine
whose `/nix/store` is the read-only mount from a container image, the default
bubblewrap mechanism fails with:

```
Can't mkdir /nix/store/<hash>: Read-only file system
```

Run the same binary through proot instead:

```sh
CRAM_MECHANISM=proot ./pot --version
```

If neither mechanism works, use the source build.

## Development

```sh
devenv shell        # rust, wt, curl, jq
cargo test          # unit + integration (fake wt/devenv)
bash tests/e2e.sh   # real wt + real devenv, throwaway stack in /tmp
```

`devenv shell` provisions the toolchain from `devenv.nix`; `flake.nix` provides
the same toolchain for `nix build`.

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

Start a thread:

```sh
pot up chat
```

This creates `threads/chat/rig` and `threads/chat/ui` on branch `stack/chat`,
then runs:

```sh
devenv -o rig path:$PWD/threads/chat/rig -o ui path:$PWD/threads/chat/ui up
```

Nothing is committed to a meta repo, because there is none: the profile
declares canonical inputs, and the thread overrides them. Canonical refs stay
the pin; the override is what makes a thread editable.

- `--thread t2` gives a second concurrent workspace with branch `stack/t2`.
- `--branch` overrides the branch name; the thread name still defaults to the
  profile name.
- `--base` sets what new branches start from.
- `--dry-run` prints every command it would run.
- `pot down` stops the processes and keeps the worktrees.
- `pot clean chat` removes worktrees and branches; refuses dirty ones unless
  `--force`.
- `pot ci chat` runs `devenv test` with **no** overrides: verification mode
  against canonical refs, which is what CI runs.
- `pot status` derives everything from the directories that exist plus
  `wt list --format=json`. There is no state file.

## Commands

```
pot up <profile> [--thread <t>] [--branch <b>] [--base <ref>] [--dry-run]
pot down <profile> [--thread <t>]
pot status [<thread>] [--json]
pot clean <thread> [--dry-run] [--force]
pot ci <profile>
pot ls
```

| Command | Does |
|---|---|
| `up <profile>` | create or reuse each repo's worktree for the thread, then `devenv up` with one override per worktree |
| `down <profile>` | run `devenv down` in the profile directory; worktrees stay |
| `status [<thread>]` | print `REPO BRANCH STATE AHEAD PATH` per row, for one thread or all of them; `--json` prints one JSON array of rows |
| `clean <thread>` | remove the thread's worktrees and branches, then `threads/<thread>`; refuses dirty worktrees and directories with no worktrunk row unless `--force`; `--dry-run` prints the commands and changes nothing |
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

## Test seams

1. `tests/manifest.rs` — manifest parsing and profile resolution.
2. `tests/plan.rs` — pure argv assembly, exact vectors.
3. `tests/{up,status,clean,ci,ls}.rs` — CLI behaviour against fake `wt` and
   `devenv` scripts that record argv.
4. `tests/e2e.sh` — two throwaway repos, real worktrunk, real devenv,
   `pot up` → HTTP checks → `pot status` → `pot clean`.

## More

- `docs/superpowers/specs/2026-10-27-pot-stack-orchestrator.md` — design.
- `docs/superpowers/plans/2026-10-27-pot-stack-orchestrator.md` — build plan.
