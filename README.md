<p align="center">
  <img src="assets/header.svg" alt="pot stack board: a labelled sample stack with illustrative sizes and first-run estimates, four repositories from different origins, and three profiles with disk and cold and cached totals" width="1200">
</p>

# pot

pot runs a stack of repositories as one devenv environment, with a separate branch and worktree per task. A task is a thread: one branch in every repo, one worktree per repo under `threads/<thread>/`, and its own devenv project under `.pot/threads/<thread>/`. Threads do not share a process manager, ports, or `.devenv` state, so two tasks can run at the same time.

pot owns the stack manifest and the thread layout. It calls `devenv` for environments and processes, and worktrunk (`wt`) for worktrees and branches. With `worktree_backend = "twig"`, git-twig creates the worktrees and worktrunk still checks, lists, and removes them.

## Requirements

- `git`
- The released `pot` artifact carries everything else. A `pot` built with `nix build .#pot` needs worktrunk (`wt`), devenv 2.4 or newer, and, for the twig backend, git-twig on `PATH`.

The released `pot` artifact is a cram binary that carries `pot`, devenv 2.4 or newer, worktrunk, and git-twig. Install it on `PATH`; `pot` puts the bundled tools in front of your own, so no separate `nix profile add` is needed.

devenv 2.4 embeds Nix (`libnix`) and opens the store in process, so no `nix` executable is needed. On a host with `/nix/store` it uses that store; without one, the artifact gives devenv a writable private store under `~/.local/share/cram`. A source build (`nix build .#pot`) uses the `devenv` on `PATH` and therefore needs the Nix store that installation uses.

`pot doctor` checks these tools (git-twig only when `worktree_backend = "twig"`), the manifest, profile directories, and the repo clones it expects. It prints the command that fixes each failure.

## Build

From a checkout, with Nix installed:

```console
$ nix build .#pot              # pot only; uses devenv and wt from PATH
$ nix build .#cram             # the release bundle: pot + devenv + worktrunk + git-twig
$ ./result/bin/pot --version
pot 0.3.1
```

CI packs `.#cram` with `cram` (see `cram.toml`). The artifact needs `git`; it carries the rest.

A release tag looks like `pot-v0.3.1`. Its version must match the `version` in `Cargo.toml` and `cram.toml`. The test stage fails when either file disagrees, so a tagged build cannot ship under the wrong version.

Building with cargo outside Nix needs Rust 1.99 or newer; `rust-toolchain.toml` pins 1.99.1. `nix develop` provides a Rust that meets that minimum, plus `wt`, `curl`, `jq`, and `git`, but not `devenv`. `bash tests/e2e.sh` needs `wt`, `devenv`, and `curl` on `PATH` and exits 0 with `skip: missing from PATH: devenv` without them; `devenv shell` has all three. `cargo test --locked` runs the suite in either shell, and from `devenv shell` `bash tests/e2e.sh` runs the end-to-end script against real `wt` and `devenv`.

## Write a manifest

Create `pot.toml` at the stack root:

```toml
[stack]
default_branch = "main"
worktree_backend = "worktrunk"   # or "twig"; optional

[repos.api]
url = "git@example.com:api.git"

[repos.web]
url = "git@example.com:web.git"

[profiles.chat]
repos = ["api", "web"]
devenv_dir = "profiles/chat"
copy_ignored_from = "cache"   # optional
```

`profiles/chat` holds the profile's `devenv.nix` and `devenv.yaml`. `pot up` refuses to write worktrees when the directory or `devenv.nix` is missing.

Defaults:

- `worktree_backend` is `worktrunk`; set it to `twig` to create worktrees with
  copy-on-write from a nearby checkout. Worktrunk still lists, reports, and
  removes them, so `status` and `clean` do not change. `POT_TWIG` overrides the
  executable, which defaults to `git-twig`.
- `clone` is `repos/<name>`, relative to the stack root.
- `ref` is `[stack].default_branch`.
- `devenv_dir` is `profiles/<profile>`.

pot keeps a canonical clone of each repo at its `clone` path and creates thread worktrees from it. `pot up`, `pot ci`, and `pot clone` create a missing clone with `git clone <url> <path>`.

`copy_ignored_from` names a thread whose gitignored files seed new threads of the profile. `pot up` copies them with `wt step copy-ignored` before devenv starts, so `node_modules`, build caches, and `.env` files arrive warm. Worktrunk reflinks where the filesystem supports it, so a multi-gigabyte copy can cost no extra disk. Start the seed thread once and keep it; a missing seed worktree is a warning, not an error.

pot finds `pot.toml` by walking up from the current directory. Set `POT_ROOT` to name the stack root explicitly.

## First run

```console
$ pot doctor
$ pot up chat
```

`pot up` clones each missing canonical repo, creates or resumes `stack/chat` in every repo, prints one line per worktree, then hands the terminal to devenv:

```text
api -> /srv/stack/threads/chat/api
web -> /srv/stack/threads/chat/web
```

Run `pot up chat --dry-run` to print the commands it would run without creating worktrees or starting devenv.

From inside a thread, `pot status` and `pot down` use that thread by default. From the stack root, `pot status` reports every thread.

## Commands

| Command | Action |
| --- | --- |
| `pot up <profile> [--thread <t>] [--branch <b>] [--base <ref>] [--dry-run]` | Clone missing repos, create or reuse the thread's worktrees, seed them from `copy_ignored_from` when set, and start devenv. |
| `pot down <profile> [--thread <t>]` | Stop the thread's devenv process manager and keep its worktrees. |
| `pot status [<thread>] [--json]` | Print one row per repo: thread, repo, branch, state, ahead, path. `--json` emits an array with the same rows. |
| `pot clean <thread> [--dry-run] [--force]` | Remove the thread's worktrees and branches, then its project directory. Refuses dirty worktrees, commits not on the default branch, and a running stack; `--force` overrides the first two. |
| `pot clone <profile> [--dry-run]` | Create the profile's missing canonical clones. |
| `pot doctor [--json]` | Check the host and stack layout. `--json` emits the report. |
| `pot ci <profile>` | Run `devenv test` in the profile directory against canonical refs, with no thread overrides. |
| `pot ls` | List profiles and threads. |

`pot up` defaults to the thread named after the profile. `pot status` and `pot down` use the thread containing the current directory first; `pot down` then falls back to the profile name, and `pot status` falls back to every thread. The default branch is `stack/<thread>`. Worktrees live at `threads/<thread>/<repo>`.

`--quiet` (or `POT_QUIET=1`) silences progress on stderr; results, warnings, and errors still print.

## Run two threads

```console
$ pot up chat --thread alice
$ pot up chat --thread bob
```

Both threads use the same profile but have separate project directories, so each has its own ports and process manager. Stop one with `pot down chat --thread alice`, then remove it with `pot clean alice`.

## Documentation

The invariants, exact subprocess calls, and non-goals are in [docs/design.md](docs/design.md). How pot compares to monorepos, Compose, microVMs, remote dev environments, worktree apps, and plain scripts is in [docs/comparison.md](docs/comparison.md). How to measure a thread's cost, and the numbers from the demo stack, are in [docs/benchmark.md](docs/benchmark.md). Release history is in [CHANGELOG.md](CHANGELOG.md).

## License

EUPL-1.2. See [LICENSE](LICENSE).

---

Made by [wito](https://wito.dev/) with 🤖 <a href="https://0rwx.com/"><img src="assets/ai-x.svg" alt="AI:X" width="32" height="32"></a>
