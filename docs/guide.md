# pot guide

**One thread, one branch, one devenv per task, across every repo in your stack.**

pot runs a stack of repositories as one devenv environment, with a separate branch and worktree per task. A task is a thread: one branch in every repo, in its own checkout of the stack. That checkout, the thread root, is a git worktree of the stack repo holding `pot.toml`, `profiles/`, one worktree per repo under `repos/`, and the thread's devenv project under `.pot/`. Threads do not share a directory, a process manager, ports, or `.devenv` state, so two tasks can run at the same time, and an agent started in one thread root sees only that thread.

pot owns the stack manifest, the thread layout, and the thread worktrees. It calls `devenv` for environments and processes, and `git` for worktrees and branches. With `worktree_backend = "twig"`, git-twig, which is linked into pot, creates the worktrees; git still checks, lists, and removes them.

> pot is pre-alpha. Expect breakage, and please [open an issue](https://github.com/slopkit/pot/issues) when you hit it.

Why it exists: [Working with multiple repositories, the easy way](https://wito.dev/blog/working-with-multiple-repositories/).

## Quick start

```console
$ curl -fsSL https://pot.slopkit.dev/install.sh | sh
```

The installer puts the newest stable release on `PATH`. The release is Linux x86_64 (or WSL2) and carries devenv, so you only need Git 2.38 or newer, curl, and network access. [pot.slopkit.dev/start](https://pot.slopkit.dev/start/) walks through a demo stack: a Rust API and an Astro app started from one manifest.

pot works best on a copy-on-write filesystem such as btrfs or XFS. With `copy_ignored_from` set, a new thread's `node_modules` and build caches are copied as reflinks there, so it starts warm and costs almost no extra disk. On ext4 the same copy is a full copy.

To use pot on your own repos, commit a manifest to a stack repo, then run two threads side by side:

```console
$ pot up app --thread fix-login
$ pot up app --thread new-billing   # in another terminal
```

Each `--thread` gets its own checkout of the stack, at `~/.local/share/slopkit/pot/<stack>/<thread>`.

## Write a manifest

Create `pot.toml` at the root of a git repo, the stack repo, and ignore the folders pot fills:

```gitignore
/repos/
/.pot/
```

```toml
[stack]
default_branch = "main"
worktree_backend = "git"   # or "twig"; optional
threads_dir = "../stack.threads"   # optional; default under ~/.local/share

[repos.api]
url = "git@example.com:api.git"

[repos.web]
url = "git@example.com:web.git"

[profiles.chat]
repos = ["api", "web"]
devenv_dir = "profiles/chat"
copy_ignored_from = "cache"   # optional
copy_exclude = ["target/"]    # optional, needs copy_ignored_from
```

`profiles/chat` holds the profile's `devenv.nix` and `devenv.yaml`. `pot up` refuses to write worktrees when the directory or `devenv.nix` is missing.

`pot up` runs `devenv --from path:<devenv_dir> -o <repo> path:<worktree> … up`, overriding each profile repo that `devenv.yaml` declares as an input (`<repo>: { url: path:../../repos/<repo>, flake: false }`) with the thread's worktree. A repo the profile lists but `devenv.yaml` does not declare still gets its worktree, so it is there to read or edit, but devenv does not see it; `pot up` names such repos. devenv refuses to override an input it does not declare, so pot leaves them out of the `-o` list.

Defaults:

- `worktree_backend` is `git`; set it to `twig` to create worktrees with
  copy-on-write from a nearby checkout. git still lists, reports, and removes
  them, so `status` and `clean` do not change. `"worktrunk"` is still accepted
  as an alias for `git`, with a warning, until 1.0.
- `clone` is `repos/<name>`, relative to the stack root. Canonical clones always live in the primary checkout, the stack repo's main worktree.
- `threads_dir` is `$XDG_DATA_HOME/slopkit/pot/<stack root name>` (`~/.local/share/slopkit/pot/<stack root name>` when `XDG_DATA_HOME` is unset). A value in the manifest is relative to the primary checkout and must lie outside it. `pot new` and `pot up --thread` create thread roots there. `pot migrate` moves worktrees by renaming them, so keep `threads_dir` on the same filesystem as the stack.
- `ref` is `[stack].default_branch`.
- `devenv_dir` is `profiles/<profile>`.

pot keeps a canonical clone of each repo at its `clone` path and creates thread worktrees from it. `pot up`, `pot ci`, and `pot clone` create a missing clone with `git clone <url> <path>`. `pot pull` is the only command that moves a canonical ref: it fetches the repo's `ref` and fast-forwards the clone to `origin/<ref>`.

`copy_ignored_from` names a thread whose gitignored files seed new threads of the profile. `pot up` copies them from the seed thread's `repos/<repo>` before devenv starts, so `node_modules`, build caches, and `.env` files arrive warm. The copy reflinks where the filesystem supports it (btrfs, XFS, APFS), so a multi-gigabyte copy can cost no extra disk. Files that already exist in the thread are kept, symlinks stay symlinks, and modification times are kept, so build tools see the copies as up to date. Start the seed thread once and keep it; a missing seed worktree is a warning, not an error.

A `.worktreeinclude` file at the root of the seed worktree narrows the copy: it uses gitignore syntax, and only ignored files it matches are copied. `copy_exclude` lists gitignore patterns that are never copied, in every repo of the profile. Folders of other version control systems (`.jj`, `.hg`, `.svn`, and others) and worktrees nested inside the seed are never copied.

pot finds `pot.toml` by walking up from the current directory. Set `POT_ROOT` to name the stack root explicitly.

## First run

```console
$ pot doctor
$ pot new login --profile chat
$ cd ~/.local/share/slopkit/pot/stack/login
$ pot up chat
```

`pot new` adds a checkout of the stack at `<threads_dir>/login` on branch `stack/login`, then a worktree of every repo the profile lists. `pot up` clones each missing canonical repo, creates or resumes the thread's worktrees, prints one line per worktree, then hands the terminal to devenv:

```text
api -> /home/me/.local/share/slopkit/pot/stack/login/repos/api
web -> /home/me/.local/share/slopkit/pot/stack/login/repos/web
```

Run `pot up chat --dry-run` to print the commands it would run without creating worktrees or starting devenv.

pot finds thread roots from the stack repo's worktree list, so a checkout made by T3 or by plain `git worktree add` is a thread too: run `pot up` inside it, and repo worktrees it already has are used as they are.

The primary checkout can hold one thread of its own: `pot up chat` there switches the canonical clones to the thread branch instead of adding worktrees, and `pot clean` switches them back.

Every command uses the thread of the checkout it runs in. From a primary checkout with no thread, `pot status` reports every thread.

To pick up upstream work, stop the stack, pull, and start it again:

```console
$ pot down chat
$ pot pull chat
$ pot up chat
```

`pot pull` without an argument opens a numbered checklist of the manifest's repos and needs a terminal on stdin (otherwise it exits 2: pass a profile, a profile and repo, or `--all`): every repo starts selected, one line toggles numbers, a blank line confirms. `pot pull <profile>` selects the profile's repos in profile order, `pot pull <profile> <repo>` selects one, and `pot pull --all` selects every repo in repo-name order. Every thread worktree that lists a selected repo is rebased onto the new base, so no thread is left on a mixed set of bases. A dirty or mid-rebase worktree, a dirty canonical clone, and a local ref with commits not on its origin stop the run instead of being overwritten. `--dry-run` prints the git commands without moving a ref.

What each refusal means and how to clear it is in [docs/recipes/upgrade-pins.md](recipes/upgrade-pins.md).

## Commands

| Command | Action |
| --- | --- |
| `pot up <profile> [--thread <t>] [--branch <b>] [--base <ref>] [--dry-run]` | Clone missing repos, create or reuse the thread's worktrees, seed them from `copy_ignored_from` when set, and start devenv. |
| `pot new <thread> [--profile <p>] [--branch <b>] [--base <ref>] [--dry-run]` | Add the thread's checkout of the stack at `<threads_dir>/<thread>`; with `--profile`, also its repo worktrees. Prints the path. |
| `pot down <profile> [--thread <t>]` | Stop the thread's devenv process manager and keep its worktrees. |
| `pot status [<thread> \| --all] [--json]` | Print one row per repo: thread, repo, branch, state, ahead (commits whose work is not on the repo's ref yet; 0 once merged), path. `--json` emits an array with the same rows. |
| `pot clean <thread> [--dry-run] [--force]` | Remove the thread's worktrees and branches, then its checkout and its stack branch (kept when not merged). The primary checkout's thread switches the clones back to their refs. Refuses dirty worktrees, commits not on the repo's ref, and a running stack; `--force` overrides the first two. A branch whose work is already on the ref, including through a squash merge, counts as merged. |
| `pot clone <profile> [--dry-run]` | Create the profile's missing canonical clones. |
| `pot pull [<profile> [<repo>]] [--all] [--dry-run]` | Fast-forward the selected canonical clones to `origin/<ref>`, then rebase every thread worktree that lists those repos. No argument opens the picker; `<profile>` uses profile order and `--all` uses repo-name order. A clone on a thread branch moves its ref without a checkout. Refuses dirty or mid-rebase worktrees, a dirty canonical clone on its ref, a detached clone, and a local ref with commits not on its origin. A detached thread worktree goes back to the thread's branch when it is clean and its commit is on that branch or on the repo's ref; otherwise its thread is skipped with a warning. |
| `pot doctor [--json]` | Check the host and stack layout. `--json` emits the report. |
| `pot ci <profile>` | Run `devenv test` in the profile directory against canonical refs, with no thread overrides. |
| `pot ls` | List profiles and threads, with each thread's checkout. |
| `pot migrate [--keep <thread>] [--dry-run]` | Move threads from the old `threads/<thread>` layout into their own checkouts, keeping branches, commits, uncommitted changes, and `.devenv/state`. |
| `pot analytics [on\|off]` | Print or change anonymous command telemetry, kept in `$XDG_CONFIG_HOME/pot/analytics.toml`. `DO_NOT_TRACK=1` or `SLOPKIT_ANALYTICS=off` also turn it off. See the README's Telemetry section for what is sent. |

Commands use the thread of the checkout they run in. A thread's name is its checkout's directory name. Its branch is the one its repos already share, else the checkout's own branch (when it is not the default branch), else `stack/<thread>`. Worktrees live at `<thread root>/repos/<repo>`.

### Upgrading from `threads/`

pot 0.5 and earlier kept every thread under `threads/<thread>/` in one stack root. pot now refuses that layout and names the fix:

```console
$ pot migrate --dry-run
$ pot migrate
```

A checkout with one old thread keeps it in place; the others move to `threads_dir`. In a checkout holding several, `--keep <thread>` names the one that stays. A profile that derived paths from `.pot/threads/<thread>` must now use `<thread root>/repos/<name>`.

`--quiet` (or `POT_QUIET=1`) silences progress on stderr; results, warnings, and errors still print.

## Run two threads

```console
$ pot up chat --thread alice
$ pot up chat --thread bob
```

Both threads use the same profile but have separate checkouts, so each has its own ports and process manager. Stop one with `pot down chat --thread alice`, then remove it with `pot clean alice`.

## Requirements

- `git` 2.38 or newer (`pot clean` and `pot status` use `git merge-tree --write-tree`)
- Linux or WSL2. macOS should work but is untested. Native Windows is not supported; run pot inside WSL2, with the stack on the Linux filesystem rather than under `/mnt/c`.
- The released `pot` artifact carries everything else. A `pot` built with `nix build .#pot` needs devenv 2.4 or newer on `PATH`.

The released `pot` artifact is a cram binary that carries `pot` (with git-twig linked in) and devenv 2.4 or newer. Install it on `PATH`; `pot` puts the bundled tools in front of your own, so no separate `nix profile add` is needed.

devenv 2.4 embeds Nix (`libnix`) and opens the store in process, so no `nix` executable is needed. On a host with `/nix/store` it uses that store; without one, the artifact gives devenv a writable private store under `~/.local/share/cram`. A source build (`nix build .#pot`) uses the `devenv` on `PATH` and therefore needs the Nix store that installation uses.

`pot doctor` checks these tools and the git version, the manifest, profile directories, and the repo clones it expects. It prints the command that fixes each failure.

## Build

From a checkout, with Nix installed:

```console
$ nix build .#pot              # pot only; uses devenv from PATH
$ nix build .#cram             # the release bundle: pot + devenv
$ ./result/bin/pot --version
pot 0.6.3
```

CI packs `.#cram` with `cram` (see `cram.toml`). The artifact needs `git`; it carries the rest.

Building with cargo outside Nix needs Rust 1.99 or newer; `rust-toolchain.toml` pins 1.99.1. `nix develop` provides a Rust that meets that minimum, plus `curl`, `jq`, and `git`, but not `devenv`. `bash tests/e2e.sh` needs `git`, `devenv`, and `curl` on `PATH` and exits 0 with `skip: missing from PATH: devenv` without them; `devenv shell` has all three. `cargo test --locked` runs the suite in either shell, and from `devenv shell` `bash tests/e2e.sh` runs the end-to-end script against real `git` and `devenv`.

### Releasing

A release tag looks like `pot-v0.5.0`. Its version must match `cram.toml`, `Cargo.toml` and `Cargo.lock`; `cram:release` runs `cram version check` before it builds, so a tag whose version disagrees fails.

To cut a release, run a pipeline on `main` with the variable `CRAM_BUMP_PART` set to `patch`, `minor` or `major`, then play the manual `cram:bump` job. It runs `cram bump`, commits `cram.toml`, `Cargo.toml` and `Cargo.lock`, tags `pot-vX.Y.Z` and pushes both with `CRAM_PUSH_TOKEN`; the tag pipeline builds and publishes the artifact. Write the `CHANGELOG.md` entry before the bump.

## Documentation

The invariants, exact subprocess calls, and non-goals are in [docs/design.md](design.md). How to upgrade pins, and the fix for each refusal, is in [docs/recipes/upgrade-pins.md](recipes/upgrade-pins.md). How pot compares to monorepos, Compose, microVMs, remote dev environments, worktree apps, and plain scripts is in [docs/comparison.md](comparison.md). How to measure a thread's cost, and the numbers from the demo stack, are in [docs/benchmark.md](benchmark.md). Release history is in [CHANGELOG.md](../CHANGELOG.md).

## License

EUPL-1.2. See [LICENSE](../LICENSE).

