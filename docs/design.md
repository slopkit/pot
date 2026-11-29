# pot design

`pot` holds a stack of repositories and cooks it into a running dev
environment. It owns three things: the stack manifest, the per-task
workspace ("thread"), and the command that composes them. It owns nothing
else.

## Why it exists

A stack is several repositories that only work together. Today that means
sibling checkouts, hand-written symlinks, unpinned CI components, and per-repo
branch juggling. `pot` replaces that with two declarative things: a manifest
and a thread.

| Layer | Owner |
|---|---|
| repo set, refs, ports, locks, processes | devenv (`inputs`, `imports`, `-o`, `devenv.lock`) |
| git objects, refs, worktree registry | git (`worktree add/list/remove`, `status`, `merge-tree`); git-twig, linked into pot, for creation when configured |
| manifest, thread layout, override assembly, thread worktrees, seed copy | **pot** |

pot writes no git objects or refs itself and evaluates no Nix. It is a small,
testable orchestrator with two subprocess boundaries: git and devenv. It owns
the thread worktrees through git's porcelain commands (see
[ADR 0001](adr/0001-pot-owns-worktrees-through-git.md)).

## Invariants

1. **One thread, one branch name, every repo.** A thread is identified by a
   branch (`stack/<thread>` by default). git forbids the same branch in two
   worktrees of one repo, so the branch *is* the thread id.
2. **Threads live in one directory.** `threads/<thread>/<repo>` holds every
   worktree of that thread. `repos/<name>` holds the canonical clone.
3. **Each thread has its own devenv project.** `.pot/threads/<thread>` is the
   working directory for that thread's devenv commands. It holds `.devenv`,
   `devenv.lock`, the process manager state, and a `profile` marker. Two
   threads of one profile can run at the same time without sharing ports or
   processes.
4. **No worktree state file.** A thread's worktree state is derived: the
   directories that exist, plus `git worktree list --porcelain -z` and
   `git status --porcelain=v2` per repo. The profile
   marker under `.pot` records which profile started the thread; it does not
   describe worktree state.
5. **devenv is executed, never reimplemented.** Composing the stack is
   `devenv --from path:<profile> -o <repo> path:<worktree> … up` from
   `.pot/threads/<thread>`.
6. **Canonical inputs, per-thread overrides.** The profile's `devenv.yaml`
   declares canonical inputs; the thread supplies `-o` overrides. The same
   profile therefore serves the working loop and CI verification.
7. **Machine-readable subprocesses.** pot reads only git's porcelain and
   `-z` output and passes every path and branch explicitly, so a user's
   aliases, color, and default-branch settings cannot change what pot parses.
   git's own hooks (such as `post-checkout`) still run, as they would for the
   same command typed by hand. git-twig runs as `pot __twig`, a child of the
   same binary, so its version is the one pot was built with.
8. **A missing canonical clone is a precondition pot can fix.** `up`, `ci`,
   and `clone` create `repos/<name>` with a plain `git clone <url> <path>`
   when the checkout is absent. Only `pull` moves a canonical ref, and only
   forward: it fetches `origin/<ref>` and fast-forwards, so a clone with local
   commits or local changes is refused, never reset. `git worktree add` (or
   git-twig) creates thread branches, and `clean` deletes them with
   `git branch -D` only after removing their worktree; `pull` rebases the
   checked-out thread branch in place with the same porcelain command a user
   would type.
9. **Seeding is best effort.** When a profile names `copy_ignored_from`,
   `up` copies each repo's gitignored files from `threads/<seed>/<repo>` into
   the new worktree before devenv starts. The source must be a registered
   worktree of the same canonical clone. A missing seed worktree, a folder
   that is not a worktree of that clone, or a failed copy is a warning: the
   thread still starts, cold. pot never seeds from itself.
10. **Merged means the ref already has the work.** A thread branch is merged
    when merging it into the repo's local `ref` would change nothing
    (`git merge-tree --write-tree`), so a squash or rebase merge counts.
    `ahead` counts only the commits after the newest first-parent commit that
    is already merged, and is 0 for a merged branch, so `clean` needs no
    `--force` after an MR lands.

## Manifest

`pot.toml` at the stack root.

```toml
[stack]
default_branch = "main"
worktree_backend = "twig"  # optional; default "git"

[repos.api]
url = "git@example.com:api.git"
clone = "repos/api"          # local clone, relative to the root
ref = "main"                 # base for new thread branches

[repos.web]
url = "git@example.com:web.git"
clone = "repos/web"

[profiles.chat]
repos = ["api", "web"]
devenv_dir = "profiles/chat"  # directory holding devenv.nix + devenv.yaml
copy_ignored_from = "cache"   # optional: seed new threads from thread "cache"
copy_exclude = ["target/"]    # optional: gitignore patterns never copied
```

- `clone` defaults to `repos/<name>`.
- `ref` defaults to `[stack].default_branch`.
- A profile's `devenv_dir` defaults to `profiles/<profile>`.
- `worktree_backend` is `git` (default) or `twig`. Twig creates the worktree
  from a nearby checkout with CoW; git still lists, reports, and removes it,
  so `status`, `clean`, and the branch checks do not change. `worktrunk` is a
  deprecated alias for `git`, accepted with a warning until 1.0.
- `copy_ignored_from` is optional and names a thread. It must be a plain
  name, and a thread may not seed itself.
- `copy_exclude` is optional, takes gitignore patterns, applies in every repo
  of the profile, and is an error without `copy_ignored_from`.
- Repo and profile names use letters, digits, `.`, `_`, and `-`, and do not
  start with a dot. Thread names given to `pot up --thread`,
  `pot status <thread>`, and `pot clean <thread>` follow the same rule.
- `clone` and `devenv_dir` are relative to the root and may not contain `..`.
- A profile must list at least one repo and may not list one twice.
- Unknown keys are errors. A typo such as `branch =` instead of `ref =` fails
  instead of being ignored.
- Unknown repo names in a profile are a hard error listing the known ones.

## CLI

```
pot up <profile> [--thread <t>] [--branch <b>] [--base <ref>] [--dry-run]
pot down <profile> [--thread <t>]
pot status [<thread>] [--json]
pot clean <thread> [--dry-run] [--force]
pot clone <profile> [--dry-run]
pot pull [<profile> [<repo>]] [--all] [--dry-run]
pot doctor [--json]
pot ci <profile>
pot ls
```

- `up` materializes the thread (worktree per repo), creates its project
  directory, optionally seeds it from `copy_ignored_from`, then execs devenv
  there. `--dry-run` prints the plan (worktree paths, branch, a `# copy …`
  line per seeded repo, and the `-o` arguments) without touching anything
  except read-only git calls.
- `down` runs `devenv --from path:<profile> down` in the thread's project
  directory; worktrees stay. The default thread is the one containing the
  current directory, else the profile name.
- `status` prints one row per repo: thread, repo, branch, dirty, ahead, path.
  Dirty means staged, modified, untracked, renamed, deleted, or conflicted
  files, or a submodule with changes; ignored files never count.
  `--json` emits the same data as an array. With no argument, it reports the
  thread containing the current directory, or every thread when run from the
  stack root.
- `clean` removes a thread's worktrees and branches, then `threads/<thread>`
  and `.pot/threads/<thread>`. It refuses dirty worktrees, commits not on the
  repo's ref, a running stack, and directories that are not worktrees of
  their repo; `--force` overrides the first two. A registered worktree whose
  directory is gone is pruned, and its branch kept.
- `clone` creates missing canonical checkouts from the manifest URLs. `up`
  and `ci` do the same automatically before they need the checkouts.
- `pull` moves canonical refs and replays threads. With no argument it opens a
  numbered checklist on the terminal: `ALL` and every repo start selected, one
  input line toggles numbers, a blank line confirms, and EOF or an empty
  confirmation prints `nothing selected` and exits 0. A non-terminal stdin is
  exit 2 with a hint to pass a profile, a profile and repo, or `--all`. `<profile>` selects the
  profile's repos in profile order, `<profile> <repo>` selects one of them
  (exit 2 otherwise), and `--all` selects every manifest repo in repo-name
  order, which is how the manifest map is already keyed. Threads follow the selected
  repos: every thread whose profile lists a selected repo replays, including
  threads of other profiles, and a repo the thread's profile no longer lists
  is left alone. The read-only preflight refuses a running process manager, a
  worktree already mid-rebase, a worktree on a detached HEAD, and a dirty
  worktree in a selected repo before any ref moves; a missing worktree, or a
  directory that is not a git worktree, is a warning and a per-repo skip. Phase 1
  clones a missing canonical checkout, refuses a clone whose HEAD is not the
  repo's `ref` (except a clone this run created, which is checked out), a
  dirty clone, and a local ref with commits not on `origin/<ref>`, then runs
  `fetch` and `merge --ff-only`. Only after every pin moved does phase 2 run
  `rebase <ref>` in each qualifying worktree, stopping at the first conflict
  with `--continue`/`--abort` hints. `--dry-run` prints the mutating commands
  and runs only the read-only checks. A manifest `ref` that is empty, starts
  with `-`, or contains whitespace is exit 2 before git runs.
- `doctor` is read-only. It checks `pot.toml`, `git` 2.38 or newer, `devenv`
  2.4 or newer, profile directories, and canonical clones, then names the
  fixing command for each failure. A leftover `.pot/worktrunk.toml` is a
  warning. `--json`
  emits the same report. When `pot` runs from a cram artifact (`CRAM_SELF`
  set) and a bundled tool is missing, the hint names the artifact to reinstall
  instead of a `nix profile add`.
- `ci` runs `devenv test` in the profile directory with **no** overrides:
  verification mode against canonical refs.
- `ls` lists profiles and threads.

Thread defaults: `up` uses `<profile>`; `down` and `status` use the thread
containing the current directory. `down` then falls back to `<profile>`, and
`status` falls back to every thread. Branch default: `stack/<thread>`.

## Subprocess contracts

Git, once per repo whose `clone` path is missing:

```
git clone <url> <clone>
```

Git, `pull` only. Read-only checks first, then the ref moves:

```
git -C <clone> rev-parse --abbrev-ref HEAD
git -C <clone> status --porcelain
git -C <clone> rev-list --count origin/<ref>..<ref>
git -C <clone> checkout <ref>                 # only a clone this run created
git -C <clone> fetch origin <ref>
git -C <clone> rev-list --count <ref>..origin/<ref>
git -C <clone> merge --ff-only origin/<ref>
git -C <worktree> rev-parse --git-path rebase-merge   # also rebase-apply
git -C <worktree> status --porcelain
git -C <worktree> rebase <ref>
```

`rev-parse --git-path` always prints a path; only the directory's existence
means a rebase is in progress. `pull` never uses `reset --hard`, `--autostash`,
or `git fetch origin <ref>:<ref>` (git refuses to update a checked-out
branch).

Git, worktrees, from `clone`. Before creating, pot reads the registry and
checks whether the branch exists:

```
git -C <clone> worktree list --porcelain -z
git -C <clone> show-ref --verify --quiet refs/heads/<branch>
git -C <clone> show-ref --verify --quiet refs/heads/<base>   # else refs/remotes/origin/<base>
git -C <clone> worktree add -b <branch> <worktree> <base>     # new branch
git -C <clone> worktree add <worktree> <branch>               # existing branch
```

A worktree already registered at the planned path on the thread branch is
resumed. One on another branch, or the branch checked out at another path,
stops the run with the path named. The base is the local branch when it
exists, else `origin/<base>`, else the name as given.

With `worktree_backend = "twig"`, creation is one call per repo, from `clone`,
through pot's own binary:

```
pot __twig new -b <branch> <worktree> <base>   # new branch
pot __twig new <worktree> <branch>             # existing branch
```

`POT_TWIG` overrides the command for tests. A missing path after a successful
twig run is a failure. Every other worktree command is git's.

Git, `status` and `clean`, per worktree and its clone:

```
git -C <worktree> status --porcelain=v2 -z --untracked-files=normal --ignore-submodules=none
git -C <clone> rev-list --count <head>..<ref>                         # behind
git -C <clone> rev-list --count <ref>..<head>                         # 0: not ahead
git -C <clone> rev-list --reverse --first-parent <ref>..<head>
git -C <clone> rev-parse --verify <ref>^{tree}
git -C <clone> merge-tree --write-tree <ref> <commit>                 # merged?
git -C <clone> rev-list --count <newest-merged>..<head>               # ahead
git -C <clone> worktree remove --force <worktree>
git -C <clone> branch -D -- <branch>
git -C <clone> worktree prune
```

`merge-tree` exits 0 with a tree; that tree equal to the ref's tree means
merged. Exit 1 is a conflict, so not merged. Any other exit, including an
old git that lacks `--write-tree`, is a failure naming git 2.38. pot tests
the branch tip first, then the oldest first-parent commit, then
binary-searches the rest, so a long branch costs a few `merge-tree` runs.

Git, the seed copy, once per repo when the profile sets `copy_ignored_from`,
after the worktrees exist and before devenv:

```
git -C <clone> worktree list --porcelain -z      # the seed must be registered
git -C <seed-worktree> ls-files -z --others --ignored --exclude-standard --directory
```

The candidates are those ignored entries; a folder git ignores as a whole is
one entry. A `.worktreeinclude` at the seed root (gitignore syntax, matched
with the `ignore` crate) narrows them: only matches are copied, and a wholly
ignored folder is entered only when a line names a path inside it. With no
`.worktreeinclude`, every candidate is copied. `copy_exclude`, other VCS
folders (`.jj`, `.hg`, `.svn`, `.bzr`, `.pijul`, `.sl`, `.worktrees`, …), and
worktrees nested in the seed are never copied. pot copies on four threads
with reflink-or-copy, keeps entries that already exist, recreates symlinks
instead of following them, keeps modification times, and refuses to write
through a destination folder that is a symlink. Copy failures are warnings,
not failures.

devenv, from `.pot/threads/<thread>`, with one `-o <repo> path:<worktree>` per
profile repo, in profile order:

```
devenv --from path:<profile> -o <repo> path:<worktree> … up
devenv --from path:<profile> down
```

Verification mode, from `devenv_dir`:

```
devenv test
```

The profile's relative `path:` inputs resolve against the thread project
directory. pot overrides every repo input, so the canonical relative values
are still used by `ci` and `doctor`. Any other relative input in a profile
must be absolute or live under the thread project.

Executable overrides for tests: `POT_DEVENV` (default `devenv`), `POT_GIT`
(default `git`), `POT_TWIG` (default `pot __twig`), `POT_ROOT` (default: walk
up from cwd for `pot.toml`).

The released artifact is a cram binary built from `.#cram`, which carries
`devenv` beside `pot`; git-twig is linked into `pot`. cram puts the payload's
`bin` directories first on `PATH`, so the bundled tools win over host installs;
the `POT_*` overrides still take precedence. `nix build .#pot` produces the
same orchestrator without the bundled tools.

pot never invokes `nix`: devenv 2.4 links `libnix` and opens the store in
process. On a host with `/nix/store` that is the host store. When the host has
none, cram binds its private store at `/nix/store` with writable state at
`/nix/var/nix`, so devenv can evaluate and build into it. In that mode cram's
runtime sets `NIX_REMOTE=local` and `sandbox = false` (`slopkit/cram`,
`crates/runtime/src/main.rs`); pot sets neither. Builds run unsandboxed, and
every profile builds into the same store.

## Progress and output

The first `pot up` on a host is slow: devenv evaluates the profile and builds
the shell. pot reports what it is doing while that happens, and keeps the
machine-readable output clean.

- Progress and warnings go to stderr. stdout carries results: the `pot status`
  table, `--json` documents, `--dry-run` command lists, the `pot doctor`
  report, the `repo -> path` line `pot up` prints when a worktree is ready,
  and whatever `pot down` forwards from the devenv child.
- A terminal gets a phase line (`▸ [2/4] repo api`), then a spinner for the
  running action with its label and elapsed time. A pipe gets one plain line
  per action plus the command about to run, an `ok in 0.4s` line when the
  action finishes, and a `still running (15s)` heartbeat every 15 seconds
  while a long child runs, so an agent or CI log reads as text.
- `--quiet` and `POT_QUIET=1` suppress progress; warnings and errors still
  print. `POT_NO_TUI=1` forces the plain log on a terminal, and `NO_COLOR=1`
  drops colour without changing layout.
- When stdout is not a terminal and `DEVENV_TUI` is unset, the foreground
  devenv child gets `DEVENV_TUI=false`. An explicit `DEVENV_TUI` value is left
  alone.

## Error handling

- Missing `pot.toml`, malformed TOML, invalid manifest values, unknown
  profile, unknown repo: exit 2 with a message naming the file and the known
  alternatives.
- Subprocess failure: exit 1, message includes the command and the child's
  stderr tail.
- Never leave a half-built thread silent: on failure, report which repos
  were materialized.
- `up` refuses a missing profile directory or `devenv.nix` before writing any
  worktree.
- `clean` refuses a running stack and unmerged commits before removing
  anything.

## Testing seams

1. **Manifest** — pure functions; unit tests, no subprocesses.
2. **Argument assembly** — pure: given manifest + profile + thread, return
   the exact argv vectors. Unit tests assert the strings.
3. **Subprocess execution** — integration tests run the real git against
   throwaway repos in a temp root, with a private `GIT_CONFIG_GLOBAL`, and a
   fake `devenv` on `POT_DEVENV` that records argv. `pull` tests still use a
   fake git with fixtures.
4. **Real end to end** — `tests/e2e.sh`: two throwaway repos, real `git` and
   real `devenv`, run `pot up` in the background, curl both processes, run
   `pot status`, `pot down`, and `pot clean`. Not part of `cargo test`.

## Non-goals

- No Nix evaluation, no flake parsing.
- No forge operations (MRs, pipelines) in v1.
- No multi-machine state, no daemon.
- No cross-repo merge, ever: integration is per-repo MRs.
