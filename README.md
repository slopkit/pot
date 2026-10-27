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

Single binary, no Nix needed on the target (cram release, built on a `pot-v*`
tag):

```sh
curl -fsSL -o pot \
  "https://gitlab.techtailors.net/api/v4/projects/666/packages/generic/pot/0.1.0/pot-linux-amd64"
chmod +x pot && ./pot --version
```

On a machine that already has a read-only `/nix/store`, cram's default bwrap
mechanism fails with `Can't mkdir /nix/store/<hash>: Read-only file system`.
The artifact is not a closed closure: it carries the app path only, so the
loader and glibc still come from the host store. Use the proot mechanism
there:

```sh
CRAM_MECHANISM=proot ./pot --version
```

From source:

```sh
nix build .#default && ./result/bin/pot --version
```

Dev shell:

```sh
devenv shell        # rust, wt, curl, jq
cargo test          # unit + integration (fake wt/devenv)
bash tests/e2e.sh   # real wt + real devenv, throwaway stack in /tmp
```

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

## Commands

```
pot up <profile> [--thread <t>] [--branch <b>] [--base <ref>] [--dry-run]
pot down <profile> [--thread <t>]
pot status [<thread>] [--json]
pot clean <thread> [--dry-run] [--force]
pot ci <profile>
pot ls
```

`pot up chat` creates `threads/chat/rig` and `threads/chat/ui` on branch
`stack/chat`, then runs:

```sh
devenv -o rig path:$PWD/threads/chat/rig -o ui path:$PWD/threads/chat/ui up
```

Nothing is committed to the meta repo, because there is none: the profile
declares canonical inputs, and the thread overrides them. Canonical refs stay
the pin; the override is what makes a thread editable.

- `--thread t2` gives a second concurrent workspace with branch `stack/t2`.
- `--dry-run` prints every command it would run.
- `pot down` stops the processes and keeps the worktrees.
- `pot clean chat` removes worktrees and branches; refuses dirty ones unless
  `--force`.
- `pot ci chat` runs `devenv test` with **no** overrides: verification mode
  against canonical refs, which is what CI runs.
- `pot status` derives everything from the directories that exist plus
  `wt list --format=json`. There is no state file.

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
