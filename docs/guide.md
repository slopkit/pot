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

The installer puts the newest stable release on `PATH`. The release is Linux x86_64 (or WSL2), a 6 MB download, and needs Git 2.38 or newer and curl. It uses the devenv on your `PATH` and fetches one on the first `pot up` when there is none; see [devenv](#devenv). [pot.slopkit.dev/start](https://pot.slopkit.dev/start/) walks through a demo stack: a Rust API and an Astro app started from one manifest.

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

## Threads on Pile

Pile is SlopKit's git server. Its Threads take the place of merge requests: a Thread holds the conversation, review and Checks of one piece of work. pot's thread is the local checkout of such a Pile Thread, with one branch in every repo.

Install Pile's command line `pile` and sign in once. `pile login` also tells git how to sign in to that server, so `pot clone`, `pot pull` and `git push` need nothing more.

```console
$ pile login https://pile.example.com
$ pile thread start "The basket shows the wrong total" --project shop --all-repos
$ pot new basket --profile shop --pile 1f0c33a2
```

`--pile` takes what `pile` takes: the id, the end of the id, the page's address, or the branch. pot uses that Thread's branch in every repo of the profile. Where the server already has the branch, the worktree starts from those commits; elsewhere it starts from the repo's `ref`. If a server does not answer, pot stops instead of starting without those commits.

Work, commit and push as usual. A plain `git push` goes to the Pile Thread, and Pile adds a repo to the Thread when you push the branch there for the first time.

```console
$ pot open                # the Pile Thread's page
$ pot status --landing    # what it waits for before it lands
```

`pot status --landing` prints the usual table, then the Pile Thread's title, state and address, and what stands in the way of Landing. With `--json`, each row has one more key, `pile`: the page, title and state, the commit that was `pushed` and the one that `landed` for this repo, and `landing` as Pile's API gives it. It is `null` for a repo that is not on that server. Without `--landing`, `pot status` asks no server.

pot shows Landing and does not start it: run `pile thread land` in any worktree of the thread. When it has landed, `pot clean basket` removes the thread, as after a merge request.

`pot pull` rebases thread branches. If you had pushed one, the next push needs `git push --force-with-lease`. To avoid that, merge the default branch into the thread's branch instead.

pot runs `pile` in the thread's worktrees; set `POT_PILE` to use another program. pot keeps no record of its own: the branch name `thread/<title>-<id>` says which Pile Thread it is. A thread on any other branch works as before.

### Move one repo to another server

The repos of a stack can be on different servers, so a stack can move to Pile one repo at a time:

1. Finish the open merge requests of the repo, then push its branches and tags to the new server.
2. Change its `url` in `pot.toml`.
3. Run `pot doctor`. A canonical clone keeps the address it was made from, so doctor prints the `git remote set-url` command that points it, and every worktree of it, at the new one. Until then `pot pull` warns that it still pulls from the old server.

A thread can have repos on both servers. Its branch has the same name everywhere. On the repos that have not moved, push it and open a merge request there as before; `pot clean` waits until every repo's work is merged.

## Commands

| Command | Action |
| --- | --- |
| `pot up <profile> [--thread <t>] [--branch <b>] [--base <ref>] [--dry-run]` | Clone missing repos, create or reuse the thread's worktrees, seed them from `copy_ignored_from` when set, and start devenv. |
| `pot new <thread> [--profile <p>] [--branch <b> \| --pile <Pile Thread>] [--base <ref>] [--dry-run]` | Add the thread's checkout of the stack at `<threads_dir>/<thread>`; with `--profile`, also its repo worktrees, and with `--pile` on that Pile Thread's branch. Prints the path. |
| `pot down <profile> [--thread <t>]` | Stop the thread's devenv process manager and keep its worktrees. |
| `pot status [<thread> \| --all] [--landing] [--json]` | Print one row per repo: thread, repo, branch, state, ahead (commits whose work is not on the repo's ref yet; 0 once merged), path. `--json` emits an array with the same rows. `--landing` also asks Pile what the Pile Thread waits for; see [Threads on Pile](#threads-on-pile). |
| `pot open [<thread>]` | Print the address of the thread's Pile Thread, and open it in the browser when run in a terminal. |
| `pot clean <thread> [--dry-run] [--force]` | Remove the thread's worktrees and branches, then its checkout and its stack branch (kept when not merged). The primary checkout's thread switches the clones back to their refs. Refuses dirty worktrees, commits not on the repo's ref, and a running stack; `--force` overrides the first two. A branch whose work is already on the ref, including through a squash merge, counts as merged. |
| `pot clone <profile> [--dry-run]` | Create the profile's missing canonical clones. |
| `pot pull [<profile> [<repo>]] [--all] [--dry-run]` | Fast-forward the selected canonical clones to `origin/<ref>`, then rebase every thread worktree that lists those repos. No argument opens the picker; `<profile>` uses profile order and `--all` uses repo-name order. A clone on a thread branch moves its ref without a checkout. Refuses dirty or mid-rebase worktrees, a dirty canonical clone on its ref, a detached clone, and a local ref with commits not on its origin. A detached thread worktree goes back to the thread's branch when it is clean and its commit is on that branch or on the repo's ref; otherwise its thread is skipped with a warning. |
| `pot doctor [--json]` | Check the host and stack layout. `--json` emits the report. |
| `pot ci <profile>` | Run `devenv test` in the profile directory against canonical refs, with no thread overrides. |
| `pot ls` | List profiles and threads, with each thread's checkout. |
| `pot fetch-devenv [--from <file or address>]` | Fetch the devenv this pot version was tested with, ahead of the first `pot up`, and print its path. Needs no `pot.toml`. See [devenv](#devenv). |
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
- devenv 2.4 or newer. pot uses yours, or fetches one; see [devenv](#devenv).
- `pile`, only for `pot new --pile`, `pot open` and `pot status --landing`. It is not in the released artifact.

The released `pot` artifact is a cram binary that carries `pot` alone (with git-twig linked in), about 6 MB. It runs pot directly, without a sandbox.

`pot doctor` checks these tools and the git version, which devenv pot runs and where it comes from, the manifest, profile directories, and the repo clones it expects. It prints the command that fixes each failure.

### devenv

pot starts a stack with devenv 2.4 or newer. It takes the first of:

1. `POT_DEVENV`, the path of a devenv executable.
2. `devenv` on `PATH`, when `devenv --version` says 2.4 or newer. An older one is passed over.
3. The devenv pot fetched for this pot version: `~/.local/share/slopkit/pot-devenv/<version>/pot-devenv` (below `$XDG_DATA_HOME` when that is set).
4. Otherwise `pot up` and `pot ci` fetch that devenv first. pot prints one line with the address and the size, about 71 MB, unpacks it and runs it. `pot down`, `pot clean`, `pot pull` and `pot migrate` never fetch.

The fetched devenv is the second app of each pot release, `pot-devenv`: the devenv that release was tested with, in one file with everything it needs. pot fetches the one with its own version, so after `pot update` the next `pot up` fetches again and removes the older one. Until then `pot down`, `pot clean`, `pot pull` and `pot migrate` use the older one to stop a running stack or to see that one runs. When there is no devenv at all, the last three refuse a thread whose stack has been started, because pot cannot tell whether it still runs. That happens once after an update from pot 0.7.0 or older, which carried devenv inside: run `pot fetch-devenv`, then the command again. They also refuse when devenv fails instead of answering, for example because the thread's `devenv.yaml` does not parse or its processes run under process-compose. The error prints what devenv said and what to do: under process-compose, `pot down` and then the command again; otherwise repair what devenv reports first, because `pot down` needs the same devenv. A thread whose stack never started, for example because its inputs could not be locked, is not refused. The download is checked the way `pot update` checks pot: its checksums, and the signature of the release key that pot was built with. A file that fails a check, or does not start, is not kept.

The fetched devenv is the one from nixpkgs with what pot's commands run: `devenv` itself and `devenv-proxy` (for `process.proxy.enable`). Three tools that nixpkgs puts beside it are not in it:

- `cachix`, which devenv starts only for `cachix.push`. devenv takes it from `PATH`. Without one there, it gets the profile's `cachix.package` (about 190 MB unpacked) and uses that, in the version of the profile's nixpkgs. A CI job that pushes from a fresh store does so on every run, so put `cachix` on `PATH` there. Caches named in `cachix.pull` need no program.
- `nixd`, which only `devenv lsp` starts, from `PATH`. pot does not run it. Without one, `devenv lsp` ends with `nixd not found in PATH`.
- the `secretspec` command line. devenv reads secrets with the secretspec library it links and never starts the program. A process or script that calls `secretspec` itself needs `pkgs.secretspec` in the profile's `packages`.

devenv 2.4 embeds Nix (`libnix`) and opens the store in process, so no `nix` executable is needed. On a host with `/nix/store` the fetched devenv uses that store; without one, it gets a writable private store under `~/.local/share/cram`. A devenv from your `PATH` uses the Nix store that installation uses.

```console
$ pot fetch-devenv          # fetch now instead of on the first `pot up`
$ pot doctor                # the `devenv` line names the one in use
```

For a host without network access, or one that reaches the network only through a proxy (pot's fetch does not use `HTTP_PROXY` or `HTTPS_PROXY`):

- `POT_OFFLINE=1` keeps pot from fetching. `pot up` then stops before it writes anything and names the address below.
- On a machine with network access, or with `curl` through the proxy, download the file that `https://pot.slopkit.dev/devenv/.well-known/cram/versions/<pot version>` names, and the same address with `.sig` at the end. Copy both to the host, side by side, and run `pot fetch-devenv --from <file>`. pot checks them as it checks a download.
- `POT_DEVENV_URL` replaces the address pot fetches from, for a mirror with the same layout. The signature is still checked against the release key.

## Build

From a checkout, with Nix installed:

```console
$ nix build .#pot              # pot, linked against glibc
$ nix build .#static           # the static pot a release packs
$ nix build .#devenv           # the devenv a release packs as pot-devenv
$ ./result/bin/pot --version
pot 0.7.0
```

A release packs two apps with `cram` (see `cram.toml`): `pot` from `.#static`, and `pot-devenv` from `.#devenv`. `.#cram` still builds both in one tree, as the download was until 0.7.0; no release packs it. The `build` job packs `pot` as a release does and fails when the file reaches 10 MB.

Building with cargo outside Nix needs Rust 1.99 or newer; `rust-toolchain.toml` pins 1.99.1. `nix develop` provides a Rust that meets that minimum, plus `curl`, `jq`, and `git`, but not `devenv`. `bash tests/e2e.sh` needs `git`, `devenv`, and `curl` on `PATH` and exits 0 with `skip: missing from PATH: devenv` without them; `devenv shell` has all three. `cargo test --locked` runs the suite in either shell, and from `devenv shell` `bash tests/e2e.sh` runs the end-to-end script against real `git` and `devenv`.

### Releasing

A release tag looks like `pot-v0.5.0`. Its version must match both apps in `cram.toml`, `Cargo.toml` and `Cargo.lock`; the release jobs run `cram version check` before they build, so a tag whose version disagrees fails.

To cut a release, run a pipeline on `main` with the variable `CRAM_BUMP_PART` set to `patch`, `minor` or `major`, then play the manual `cram:bump` job. It runs `cram bump` for `pot-devenv` and for `pot`, commits `cram.toml`, `Cargo.toml` and `Cargo.lock`, tags `pot-vX.Y.Z` and pushes both with `CRAM_PUSH_TOKEN`. Write the `CHANGELOG.md` entry before the bump.

The tag pipeline publishes `pot-devenv` first (`pot-devenv:release`) and then `pot` (`cram:release`), so a pot that people can install always finds its devenv. Both are signed with the group's release key, `CRAM_RELEASE_KEY`, whose public half is `trusted_keys` in `cram.toml`; the variable is protected, which is why release tags are. `pot-devenv` has its own pointers in `slopkit/pot-website`, below `public/devenv/.well-known/cram`.

Releases up to 0.7.0 have no signature, and a pot from a signed release refuses an update without one. So `cram:promote` back to 0.7.0 does not reach it. The ways back are a new signed release, `pot update --version 0.7.0 --skip-signature`, or the install script, which checks a checksum and no signature.

When `devenvForPot` in `flake.nix` changes, pack `pot-devenv` and put its size into `DOWNLOAD_MB` in `src/devenv.rs`: it is the size pot announces before a fetch.

## Documentation

The invariants, exact subprocess calls, and non-goals are in [docs/design.md](design.md). How to upgrade pins, and the fix for each refusal, is in [docs/recipes/upgrade-pins.md](recipes/upgrade-pins.md). How pot compares to monorepos, Compose, microVMs, remote dev environments, worktree apps, and plain scripts is in [docs/comparison.md](comparison.md). How to measure a thread's cost, and the numbers from the demo stack, are in [docs/benchmark.md](benchmark.md). Release history is in [CHANGELOG.md](../CHANGELOG.md).

## License

EUPL-1.2. See [LICENSE](../LICENSE).

