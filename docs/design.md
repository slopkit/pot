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
testable orchestrator with two subprocess boundaries: git and devenv. A third,
`pile`, is optional and only asked. pot touches the network itself in two
places: telemetry, and the fetch of devenv on a host without one
([Which devenv](#which-devenv)). pot owns
the thread worktrees through git's porcelain commands (see
[ADR 0001](adr/0001-pot-owns-worktrees-through-git.md)).

## Invariants

1. **One thread, one branch name, every repo.** A thread is identified by a
   branch (`stack/<thread>` by default). git forbids the same branch in two
   worktrees of one repo, so the branch *is* the thread id.
2. **One thread per thread root.** A thread root is a linked worktree of the
   stack repo, so it carries its own `pot.toml` and `profiles/`. Its
   `repos/<name>` are the thread's worktrees. The primary checkout (the stack
   repo's main worktree) holds the canonical clones at `repos/<name>` and may
   hold one thread of its own, with the clones switched to its branch. No
   directory holds two threads, so an agent started in a thread root sees one
   thread. This is layout, not confinement: pot is not a sandbox
   ([ADR 0002](adr/0002-one-thread-per-thread-root.md)).
3. **Each thread has its own devenv project.** `<thread root>/.pot` is the
   working directory for that thread's devenv commands. It holds `.devenv`,
   `devenv.lock`, the process manager state, and a `profile` marker. Two
   threads of one profile can run at the same time without sharing ports or
   processes.
4. **No thread registry of pot's own.** Thread roots are found from git's
   worktree registry of the stack repo, read from disk (`.git`, `commondir`,
   `worktrees/<id>/gitdir` and `HEAD`, per gitrepository-layout(5)), so roots
   made by T3, by hand with `git worktree add`, or by `pot new` are all
   threads. A thread's name is its root's directory name. Its worktree state is
   derived: the directories that exist, plus `git worktree list --porcelain -z`
   and `git status --porcelain=v2` per repo. The primary checkout holds a
   thread when `.pot/profile` exists; the marker records which profile started
   the thread and does not describe worktree state. A stack root that is not a
   git repo is a primary checkout with no thread roots.
5. **devenv is executed, never reimplemented.** Composing the stack is
   `devenv --from path:<profile> -o <repo> path:<worktree> … up` from
   `<thread root>/.pot`.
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
   and `clone` create `repos/<name>` in the primary checkout, from any root, with a plain `git clone <url> <path>`
   when the checkout is absent. Only `pull` moves a canonical ref, and only
   forward: it fetches `origin/<ref>` and fast-forwards, so a clone with local
   commits or local changes is refused, never reset. `git worktree add` (or
   git-twig) creates thread branches, and `clean` deletes them with
   `git branch -D` only after removing their worktree; `pull` rebases the
   checked-out thread branch in place with the same porcelain command a user
   would type.
9. **Seeding is best effort.** When a profile names `copy_ignored_from`,
   `up` copies each repo's gitignored files from the seed thread's
   `repos/<repo>` (in the primary checkout, its canonical clone) into the new
   worktree before devenv starts. The source must be a registered
   worktree of the same canonical clone. A missing seed worktree, a folder
   that is not a worktree of that clone, or a failed copy is a warning: the
   thread still starts, cold. pot never seeds from itself.
10. **Merged means the ref already has the work.** A thread branch is merged
    when merging it into the repo's local `ref` would change nothing
    (`git merge-tree --write-tree`), so a squash or rebase merge counts.
    `ahead` counts only the commits after the newest first-parent commit that
    is already merged, and is 0 for a merged branch, so `clean` needs no
    `--force` after an MR lands.

11. **The branch is the link to a Pile Thread.** Pile names a Thread's branch
    `thread/<title>-<8 or 12 hex digits of its id>` and takes a push of that
    name into the Thread, also from a repository it did not have. pot uses one
    branch in every repo (invariant 1), so it stores no link. A new thread
    branch of that form starts from the server's commits when it has any, and a
    server that cannot be asked is an error: starting from the ref would leave
    out somebody's work without a word. No other branch causes a network call.
12. **pot does not speak to a Pile server.** It runs the `pile` program in a
    worktree, which finds server and repository from the remote and holds the
    sign-in. pot has no token, no address and no HTTP client for it, and starts
    no Landing. In a stack with repos on several servers pot asks from each
    worktree until one knows the Thread: exit 2 (nothing to go by) and exit 4
    (not found) mean the next one, everything else is reported.

## Manifest

`pot.toml` at the stack root.

```toml
[stack]
default_branch = "main"
worktree_backend = "twig"  # optional; default "git"
threads_dir = "../stack.threads"  # optional; where `pot new` puts thread roots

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

- `clone` defaults to `repos/<name>`, always read in the primary checkout.
- `threads_dir` defaults to `$XDG_DATA_HOME/slopkit/pot/<stack root name>`,
  with `$HOME/.local/share` for an unset or relative `XDG_DATA_HOME`, and
  `<stack root name>.threads` beside the stack when neither is usable. A
  manifest value is relative to the primary checkout. It is the one path
  that may contain `..`, and it must resolve outside the primary checkout (`pot new` exits 2 and `doctor` fails
  otherwise).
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
  start with a dot. Thread names given to `pot new`, `pot up --thread`,
  `pot status <thread>`, and `pot clean <thread>` follow the same rule.
- `clone` and `devenv_dir` are relative to the root and may not contain `..`.
- A profile must list at least one repo and may not list one twice.
- Unknown keys are errors. A typo such as `branch =` instead of `ref =` fails
  instead of being ignored.
- Unknown repo names in a profile are a hard error listing the known ones.

## CLI

```
pot up <profile> [--thread <t>] [--branch <b>] [--base <ref>] [--dry-run]
pot new <thread> [--profile <p> [--branch <b> | --pile <Pile Thread>] [--base <ref>]] [--dry-run]
pot down <profile> [--thread <t>]
pot status [<thread> | --all] [--landing] [--json]
pot open [<thread>]
pot clean <thread> [--dry-run] [--force]
pot migrate [--keep <thread>] [--dry-run]
pot clone <profile> [--dry-run]
pot pull [<profile> [<repo>]] [--all] [--dry-run]
pot doctor [--json]
pot ci <profile>
pot ls
```

- `up` materializes the thread of the checkout it runs in (a worktree per
  repo in a thread root; `git switch` of the canonical clones in the primary
  checkout), writes `.pot/profile`, optionally seeds it from
  `copy_ignored_from`, then execs devenv in `.pot`. A thread root whose
  `repos/*` are already worktrees on one branch (made by T3 or by hand) is
  adopted as it is; repos on different branches stop the run, naming each.
  `--thread <t>` names another thread; one no checkout holds is created first,
  as `pot new` does. `--dry-run` prints the plan (worktree paths, branch, a `# copy …`
  line per seeded repo, and the `-o` arguments) without touching anything
  except read-only git calls.
- `new` adds a stack worktree at `<threads_dir>/<thread>` on `stack/<thread>`
  from the primary checkout's `HEAD`, then, with `--profile`, the profile's
  repo worktrees and seed copy, without starting devenv. It prints the new
  root's path and refuses a name any checkout already has. `--pile` asks `pile`
  for the Pile Thread's branch before anything but missing canonical clones is
  created, so a wrong id leaves no checkout behind.
- `down` runs `devenv --from path:<profile> down` in the thread's project
  directory; worktrees stay. The default thread is the current checkout's.
- `status` prints one row per repo: thread, repo, branch, dirty, ahead, path.
  Dirty means staged, modified, untracked, renamed, deleted, or conflicted
  files, or a submodule with changes; ignored files never count.
  `--json` emits the same data as an array. With no argument, it reports the
  current checkout's thread, or every thread from a primary checkout that
  holds none. `--all` reports every thread. `--landing` asks `pile` about each
  thread on a Pile Thread's branch: text after the table, or a `pile` key in
  each JSON row (`null` for a repo that is not on that server). An answer that
  does not come is a warning and exit 1, after the rows.
- `open` runs `pile thread open` for the thread's branch. Exit 1 when no repo is
  on the branch of a Pile Thread, 2 in a checkout that holds no thread.
- `clean` removes a thread. In a thread root it removes the repo worktrees and
  branches, then the root itself (`git worktree remove`), then the root's stack
  branch when that is merged into `default_branch` or its origin (kept with a note
  otherwise). In the primary checkout it switches each clone back to its
  `ref`, deletes the thread branch, and removes `.pot/profile`, `devenv.lock`
  and `.devenv`. It refuses dirty worktrees, uncommitted changes to the root's
  stack files, commits on neither the repo's ref nor `origin/<ref>` (fetched
  first, so a thread merged upstream cleans without `pot pull`), a running
  stack, and directories
  under `repos/` that are not worktrees of their repo; `--force` overrides the
  dirty and unmerged checks. A registered worktree whose directory is gone is
  pruned, and its branch kept.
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
  `fetch` and `merge --ff-only`. A clone on a thread branch (the primary
  checkout's thread) skips the dirty check and moves `<ref>` without a checkout
  (`fetch . origin/<ref>:<ref>`, fast-forward only); a clone on a detached HEAD
  stops the run. Phase 2 replays the primary checkout's thread like any
  other. Only after every pin moved does phase 2 run
  `rebase <ref>` in each qualifying worktree, stopping at the first conflict
  with `--continue`/`--abort` hints. `--dry-run` prints the mutating commands
  and runs only the read-only checks. A manifest `ref` that is empty, starts
  with `-`, or contains whitespace is exit 2 before git runs.
- `doctor` is read-only. It checks `pot.toml`, `git` 2.38 or newer, which
  `devenv` pot runs (2.4 or newer) and where it comes from, profile
  directories, canonical clones, the stack repo (a warning when the root is not
  a git repo), and `threads_dir`, then names the fixing command for each
  failure. A leftover `.pot/worktrunk.toml` and threads still in the old
  `threads/<thread>` layout are warnings. `--json` emits the same report. A
  host without devenv is a warning while pot can fetch one, with
  `pot fetch-devenv` as the fix, and a failure under `POT_OFFLINE`.
- `fetch-devenv` fetches the pot-devenv of this pot version unless it is
  there, and prints its path. It reads no manifest.
- `ci` runs `devenv test` in the profile directory with **no** overrides:
  verification mode against canonical refs.
- `ls` lists profiles and threads, with each thread's root.
- `migrate` moves threads from the old `threads/<thread>` and
  `.pot/threads/<thread>` layout. A checkout holding one legacy thread and no
  repo worktrees keeps it in place; with several, `--keep` names the one that
  stays (exit 2 without it) and the rest get new roots in `threads_dir`. The
  primary checkout's kept thread becomes its own: its branches are checked out
  in the canonical clones. A canonical clone found outside the primary checkout
  moves into it. Worktrees move with `git worktree move`, so branches, commits,
  and uncommitted changes stay; `profile`, `devenv.lock` and `.devenv/state`
  move to the root's `.pot`, and the rest of `.devenv` is rebuilt. The
  read-only preflight refuses a running thread, a worktree mid-rebase or with
  submodules, a target that exists, and a move across filesystems.

Every command but `migrate`, `doctor`, `clone` and `ci` refuses a stack with
legacy threads, naming `pot migrate`.

Thread defaults: every command uses the thread of the checkout pot runs in.
Branch default: the branch the thread's repos already share, else the root's
own branch when it is not `default_branch` and the root is not the primary
checkout, else `stack/<thread>`.

## Subprocess contracts

Git, once per repo whose `clone` path is missing:

```
git clone <url> <clone>
```

Git, `pull` only. Read-only checks first, then the ref moves. The first call is
only for a clone that existed: an origin that is another repository than the
manifest's `url` (compared by host and path) is a warning, in `doctor` too:

```
git -C <clone> config --get remote.origin.url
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

For a clone on a thread branch, phase 1 replaces the dirty check and
`merge` with:

```
git -C <clone> fetch origin <ref>
git -C <clone> fetch . origin/<ref>:<ref>     # fast-forward only
```

`rev-parse --git-path` always prints a path; only the directory's existence
means a rebase is in progress. `pull` never uses `reset --hard` or
`--autostash`, and updates a ref with `fetch .` only when no worktree has it
checked out (git refuses otherwise).

Every `git -C <dir>` call sets `GIT_CEILING_DIRECTORIES` to the parent of
`<dir>`, so a broken clone or worktree is an error rather than silently
resolving to the enclosing stack repo.

Git, the stack repo and the primary checkout's thread:

```
git -C <primary> worktree add [-b] stack/<thread> <threads_dir>/<thread> HEAD   # new
git -C <clone> switch [-c] <branch> [<base>]                                    # up, primary
git -C <clone> switch <ref>                                                     # clean, primary
git -C <root> status --porcelain=v2 … -- . ':(exclude)<clone>'… ':(exclude).pot'   # clean
git -C <primary> worktree remove --force <root>                                 # clean
git -C <primary> branch -D -- stack/<thread>                                    # clean, merged
```

Git, `migrate`:

```
git -C <clone> worktree move <old> <root>/repos/<repo>
mv <stray clone> <primary>/repos/<repo>
git -C <clone> worktree repair <worktree>…
```

Git, worktrees, from `clone`. Before creating, pot reads the registry and
checks whether the branch exists:

```
git -C <clone> worktree list --porcelain -z
git -C <clone> show-ref --verify --quiet refs/heads/<branch>
git -C <clone> show-ref --verify --quiet refs/heads/<base>   # else refs/remotes/origin/<base>
git -C <clone> worktree add -b <branch> <worktree> <base>     # new branch
git -C <clone> worktree add <worktree> <branch>               # existing branch
```

For a new branch with the name of a Pile Thread, in a clone that has an origin,
pot asks for the server's branch first and starts from it when there is one:

```
git -C <clone> remote get-url origin
git -C <clone> ls-remote --heads origin refs/heads/<branch>
git -C <clone> fetch --quiet origin +refs/heads/<branch>:refs/remotes/origin/<branch>
git -C <clone> config branch.<branch>.remote origin
git -C <clone> config branch.<branch>.merge refs/heads/<branch>   # so `git push` needs no names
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

devenv, from `<thread root>/.pot`, with one `-o <repo> path:<worktree>` per
profile repo, in profile order:

```
devenv --from path:<profile> -o <repo> path:<worktree> … up
devenv --from path:<profile> down
```

pile, from a worktree or, for `pot new --pile`, a canonical clone:

```
pile thread show --json -- <Pile Thread>           # new --pile, status --landing
pile thread open [--print] -- <branch>             # open, status --landing
pile thread land --status [--json] -- <branch>     # status --landing
pile repo list --json                              # status --landing
```

Verification mode, from `devenv_dir`:

```
devenv test
```

The profile's relative `path:` inputs resolve against the thread project
directory. pot overrides every repo input, so the canonical relative values
are still used by `ci` and `doctor`. Any other relative input in a profile
must be absolute or live under the thread project.

Executable overrides for tests: `POT_DEVENV` (default: see below), `POT_GIT`
(default `git`), `POT_PILE` (default `pile`), `POT_TWIG` (default `pot __twig`), `POT_ROOT` (default: walk
up from cwd for `pot.toml`).

### Which devenv

A release is two cram apps with one version (`cram.toml`): `pot`, the static
pot alone, which cram runs in place without bwrap or proot (`relocatable`), and
`pot-devenv`, devenv with its closure. See
[ADR 0003](adr/0003-devenv-is-fetched-not-bundled.md).

`src/devenv.rs` chooses the devenv, in this order: `POT_DEVENV`; `devenv` on
`PATH` when `devenv --version` reports 2.4 or newer; the pot-devenv of this pot
version at `<data>/slopkit/pot-devenv/<version>/pot-devenv`; otherwise a fetch
of that file. `up` and `ci` fetch, before the first worktree is written.
`down` and the "is it still running" check of `clean`, `pull` and `migrate`
never do. When nothing in this order is there, they take the pot-devenv that
another pot version fetched: after `pot update` that one started the running
stack. With no devenv at all, `clean`, `pull` and `migrate` refuse a thread
in which a stack may have started, because nobody can say whether it still
runs; an update from a pot that carried its devenv ends there. The sign is
`run` or `state` in the thread's `.devenv`, or in a directory of
`.devenv/profiles` when `devenv.yaml` sets a `profile:`. devenv's shell makes
both before the first process, and an `up` that fails earlier, for example
because the inputs cannot be locked, leaves neither. They refuse such a thread
too when devenv fails without an answer. `devenv processes list` exits 1 for a
stopped stack and for every error, so only its words "No process manager is
running" mean stopped. A missing PID file does not: devenv writes it only once
every process is ready. `POT_OFFLINE` forbids the fetch, and the error names the
address and `pot fetch-devenv --from <file>`.

pot has no download, checksum or signature code. The fetch is one call into
cram's library, `cram_core::update::offered`, the check a cram app runs on its
own update: it reads the pointer `<base>/versions/<version>`, follows it once,
compares the fingerprint and every NAR hash, and requires a signature by one of
the release's `trusted_keys`. The address and the keys are read from
`cram.toml` when pot is built; `POT_DEVENV_URL` replaces the address, never the
keys. cram's client does not use `HTTP_PROXY` or `HTTPS_PROXY`. pot adds three
things: it refuses another version than its own; it holds a lock on
`<data>/slopkit/pot-devenv/.lock` so that a second pot waits instead of
downloading again; and it writes the file under a temporary name, runs it once
with `--version`, and only then renames it. A file that does not start is an
error and is removed. So no pot ever runs half a
download, and no two pots unpack devenv's closure at once, which cram's
launcher does not guard against.

The fetched file is an executable: cram's launcher in front of devenv's
closure. pot runs it wherever it would run `devenv`.

pot never invokes `nix`: devenv 2.4 links `libnix` and opens the store in
process. On a host with `/nix/store` that is the host store. When the host has
none, the launcher of pot-devenv binds cram's private store at `/nix/store`
with writable state at `/nix/var/nix`, so devenv can evaluate and build into
it. In that mode cram's runtime sets `NIX_REMOTE=local` and `sandbox = false`
(`slopkit/cram`, `crates/runtime/src/main.rs`); pot sets neither. Builds run
unsandboxed, and every profile builds into the same store. Only devenv and what
it starts run there: pot itself and the git it calls see the host as it is.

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
   fake git with fixtures. `tests/devenv.rs` serves a small signed pot-devenv
   from a local address and a file, and checks the order pot looks in.
4. **Real end to end** — `tests/e2e.sh`: two throwaway repos and a stack
   repo, real `git` and real `devenv`. It runs two thread roots at once, curls
   every process of both, and runs `pot status`, `pull`, `down`, and `clean`.
   Not part of `cargo test`.

## Non-goals

- No Nix evaluation, no flake parsing.
- No forge operations (MRs, pipelines, starting a Landing). pot only shows what
  Pile says about a thread.
- No multi-machine state, no daemon.
- No cross-repo merge, ever: integration is per-repo MRs.
