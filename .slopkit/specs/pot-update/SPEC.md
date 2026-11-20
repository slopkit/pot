# Update canonical clones and replay threads

Status: draft (`kit::spec`).

## Problem statement

`pot` keeps a canonical clone per repo under `repos/<name>` (or the manifest's
`clone`) and branches one worktree per thread from each clone. Nothing in pot
ever fetches:

- `clone` runs `git clone <url> <path>` only when the checkout is missing.
- `up` resumes an existing thread branch with `wt switch <branch>` and does
  not read `--base` unless it creates the branch.
- `status`, `down`, `clean`, `ci`, `doctor`, and `ls` never move a ref.

So the canonical clones stay at the SHA they were cloned at, and a thread
stays based on whatever `ref` was current when it started. The only way to
pick up upstream work is a hand-written loop. `slopkit/chat-stack` ships one
today (`docs/analytics-stack.md`, "Upgrade pins"):

```sh
pot down analytics
for r in rig ui roast gawk provider quality; do
  git -C "repos/$r" fetch origin main
  git -C "repos/$r" reset --hard origin/main
  if [ -d "threads/analytics/$r/.git" ]; then
    git -C "threads/analytics/$r" fetch origin main
    git -C "threads/analytics/$r" rebase --autostash origin/main
  fi
done
pot up analytics
```

The loop hardcodes the stack's repo names, resets the canonical clone without
checking that it is clean (destroying local work), and rebases with
`--autostash`, which hides the working tree from `pot status` until the rebase
finishes. Every stack that wants to move forward copies a version of this.

The pins are pot's data, so updating them is pot's job. Today it is the one
lifecycle step pot does not own.

## Solution

One command:

```
pot update <profile> [--thread <THREAD>] [--dry-run]
```

It moves the profile's canonical clones to their latest `ref`, then replays the
profile's threads onto the new base. It refuses rather than overwrite local
work. It does not start or stop devenv, create or remove worktrees, or touch
another profile. It uses git only, so it does not need worktrunk.

## Delivery shape

- Size: medium
- Shape: single-task
- Rationale: one command with one end-to-end behaviour. An epic would have
  exactly one child, so the split is one task that carries the code, tests,
  and docs.

## User stories

1. As a stack owner, I want one command that moves a profile's canonical
   clones to the latest base ref, so I stop copying a shell loop into every
   stack.
2. As a thread owner, I want my thread branches replayed onto the new base
   without losing local work, so I can pick up upstream changes safely.
3. As an operator, I want a dry run and a refusal on dirty or running state,
   so I can see what would change before it does.

## Implementation decisions

### Command and exit codes

`pot update <profile> [--thread <THREAD>] [--dry-run]`

- Exit 0 when every selected repo and thread is done, including a run with no
  threads to replay.
- Exit 1 on a git or state failure: dirty clone or worktree, wrong clone HEAD,
  local commits on the canonical ref, fetch or merge failure, rebase conflict,
  or a worktree already mid-rebase.
- Exit 2 on usage or manifest errors: unknown profile, unknown thread, or a
  thread whose marker names another profile.

### Selecting threads

A thread belongs to the profile that created it through the marker
`.pot/threads/<thread>/profile`, written by `up`. `update` reads the markers
and trims the trailing newline. It does not infer a profile from directory
names.

- Default: every thread under `threads/` whose marker names this profile,
  sorted by name. Threads with a marker for another profile are ignored. A
  thread directory with no marker is skipped with a warning, because update
  cannot tell which profile owns it.
- `--thread <t>` selects only `t`. The thread must exist under `threads/` and
  its marker must name this profile. Otherwise update errors before touching
  anything.
- A profile with no matching threads still updates its pins and reports that
  there was nothing to replay.

### Preflight

Before moving any ref, update validates every selected thread. This keeps a
refused run from moving pins or replaying some threads while leaving others
behind.

1. Refuse a thread whose devenv process manager is still running. Reuse the
   read-only check `clean` already does: run
   `devenv --from path:<profile> processes list` in `.pot/threads/<thread>`.
   Exit 0 means running, so stop with
   `thread '<t>' is still running; stop it with pot down <profile> --thread <t>`.
   When devenv is not installed, skip the check, as `clean` does. The shared
   helper takes the action word so update says "before updating" and clean
   keeps "before cleaning".
2. Refuse a worktree that is already mid-rebase. A previous failed update
   leaves `.git/rebase-merge` or `.git/rebase-apply` in the worktree. Detect it
   and stop with `git -C <path> rebase --continue` / `--abort`.
3. For each repo in profile order, do nothing when `threads/<t>/<repo>` is
   missing. Record one warning for that repo and skip it for this thread.
   Update does not create or remove worktrees. `up` creates a worktree for a
   repo newly added to the profile.
4. Refuse a dirty worktree. Run `git -C <worktree> status --porcelain`; any
   output is dirty. Stop on the first thread with dirty worktrees, naming every
   dirty repo in that thread. No `--autostash`: a stash conflict would leave a
   state `pot status` cannot show, and the thread's files are the user's work.

Preflight is read-only, so `--dry-run` runs it too. A dry run fails on the same
dirty, running, or mid-rebase state the real run would refuse.

### Phase 1: move the pins

For each repo in profile order:

1. Ensure the canonical clone exists, using the same ensure-clone step `up` and
   `clone` run. `update` on a fresh stack therefore bootstraps it.
2. Resolve `<ref>` as the repo's `ref`, falling back to
   `[stack].default_branch`. The manifest loader already resolves this into
   each repo's base ref.
3. Check the clone's HEAD is `<ref>`. A clone on another branch or a detached
   HEAD stops the command with the repo name and a hint to switch the canonical
   clone first. The one exception is a clone that this run just created: its
   HEAD is the remote's default branch, so update checks out `<ref>` from
   `origin/<ref>` before continuing. pot does not switch a pre-existing clone.
4. Check the tree is clean with `git -C <clone> status --porcelain`. Any output
   stops the command. No reset, no checkout.
5. Fetch the base branch: `git -C <clone> fetch origin <ref>`. A fetch failure
   stops with the repo name and git's stderr.
6. Refuse a local `<ref>` with commits not on `origin/<ref>`:
   `git -C <clone> rev-list --count origin/<ref>..<ref>`. This catches both a
   diverged ref and a ref that is ahead only. `merge --ff-only` alone would not
   catch the ahead-only case, because it reports "Already up to date" and leaves
   the ref alone. Stop with the repo and commit count, and hint to move the
   commits into a thread or reset the clone deliberately.
7. Fast-forward: `git -C <clone> merge --ff-only origin/<ref>`. This cannot
   create a merge commit and cannot lose a commit. A failure stops with the repo
   name, the command, and git's stderr.

`git fetch origin <ref>:<ref>` is not used because git refuses to update a
branch that is checked out, and the clone's HEAD is `<ref>`.

Fetch and fast-forward every repo before any thread is replayed. If one repo
fails, no thread is rebased, so a thread never sits on a mixed set of bases.
Pins updated for earlier repos are kept; a retry is a no-op for them.

A dry run prints `git clone` for a missing clone, then the checkout, fetch, and
merge it would run. It runs no mutating command. For an existing clone it still
runs the read-only HEAD, clean, and local-commit checks, so a dry run fails
where the real run would.

### Phase 2: replay the threads

For every selected thread, sorted, and every repo in profile order:

1. Skip a repo whose worktree was missing in preflight, with the warning already
   recorded.
2. Replay the thread branch: `git -C <worktree> rebase <ref>`, using the local
   ref just fast-forwarded in phase 1.
3. The branch name is whatever the thread was created with, `stack/<thread>` by
   default. pot never renames it. Rebase operates on the checked-out branch.
4. The rebase target is each repo's resolved base ref, not a per-thread record.
   pot does not store the create-time `--base`, so a thread started with
   `--base some-other-ref` is replayed onto the manifest base. This is
   documented, not remembered in new state.
5. Only `<ref>` is fetched. A thread based on another branch is not replayable
   by this command.

On a rebase conflict, stop at the first one. Detect a rebase in progress with
`git -C <worktree> rev-parse --git-path rebase-merge` and the same for
`rebase-apply`. Print the thread, repo, and worktree path with
`git -C <path> rebase --continue` / `--abort`. Do not continue with other
threads. The failure report lists the threads and repos already replayed and
says whether the failing worktree is mid-rebase. Do not silently leave a
mid-rebase worktree out of the report. A retry after `--abort` is safe: the
preflight refuses a worktree still mid-rebase, and rebasing an already replayed
thread onto the same base is a no-op.

### Reporting

- Progress uses the existing phase lines: one per repo in phase 1, one per
  thread/repo in phase 2, then a summary
  (`3 pins updated, 1 already current, 1 thread replayed`).
- A repo counts as updated when its local `<ref>` moved. A thread counts as
  replayed when at least one of its repos ran a rebase, including a no-op
  rebase.
- A successful run with no matching threads prints the pin summary and
  `no threads to replay`.
- A dry run prints the commands and does not print a summary that claims they
  ran.
- On failure, print the repo or thread that failed, the command, and the stderr
  tail. Say what was already done. Do not print the success summary.

### Shared pieces

- A new update module next to the existing up and clean modules, with plan
  construction for repos in profile order and threads filtered by marker.
- Argument assembly grows helpers for `fetch`, `merge --ff-only`, `rebase`, and
  the read-only `rev-parse`, `status --porcelain`, `rev-list --count`, and
  `rev-parse --git-path` calls. They live beside the existing switch, list, and
  remove argv.
- The CLI gains the update subcommand and dispatch.
- The running-stack check moves out of clean into a shared helper so update and
  clean cannot drift.
- No manifest change, no new config key, no state file. `pot.toml` stays as it
  is.

## Edge cases

| Situation | Behavior |
|---|---|
| Canonical clone missing | Clone it first, then check out, fetch, and fast-forward (same as `up` bootstraps). |
| Canonical clone dirty, or HEAD is not `<ref>` | Stop with the repo name; no reset, no checkout. A clone created by this run may switch to `<ref>`. |
| Canonical `<ref>` ahead of or diverged from `origin/<ref>` | Stop with the repo and commit count; hint to move the commits into a thread or reset the clone deliberately. |
| `origin` removed or renamed | Fetch fails; stop with git's message and the repo name. |
| `ref` names a tag or a commit | Out of scope: `ref` is documented as a branch; `origin/<ref>` assumes a remote branch. |
| No threads of the profile | Update the pins, print that there was nothing to replay, exit 0. |
| Repo missing from a thread's directory | Warn and skip that repo for that thread. |
| Repo added to the profile after the thread was created | Warn and skip; `pot up` creates the missing worktree. |
| Repo removed from the profile | Ignored; update does not delete the stale worktree. |
| Thread worktree dirty | Stop during preflight, before any ref moves. |
| Thread already mid-rebase | Stop during preflight with continue/abort hints. |
| Rebase conflict | Stop, name thread/repo/path, hint `--continue` / `--abort`, report what was replayed. |
| Thread still running | Stop during preflight; hint `pot down`. |
| `--thread` names a thread of another profile, or a thread with no marker | Error; do not touch it. |
| Submodules / LFS | Out of scope; pot does not recurse or pull LFS. |

## Testing decisions

Unit and integration tests use the existing subprocess seam: fake executables
selected with `POT_GIT`, `POT_DEVENV`, and `POT_WT`, recording argv. The fake
git used by the test harness currently knows only `--version`. Extend it with
the same environment knobs the fake worktrunk has, for the HEAD ref, porcelain
status, local commit count, rebase-in-progress path, and per-subcommand exit
status. Tests then assert the exact argv and order, not just the exit code.

Cover at this seam:

- Thread selection: sorted markers for this profile, another profile ignored,
  missing marker warned, `--thread` accepted for this profile and rejected for
  another, no threads.
- Phase 1 order and argv: profile repo order, repo `ref` then
  `[stack].default_branch`, fetch, local-commit refusal, fast-forward.
- Preflight refusals: dirty worktree stops before any pin command, running
  thread, mid-rebase worktree.
- Phase 2: rebase uses the local ref, missing worktree warning, conflict stops
  and names thread/repo/path.
- Dry run: prints commands, runs no mutating git command, still fails on a
  dirty worktree or clone.
- Exit codes: 0, 1, and 2 for a wrong-profile thread.

End to end, against local origins, no network. Extend the existing end-to-end
script after `pot down` and before `pot clean`:

- Advance one origin and add a commit on the thread. `pot update chat --thread
  e2e` leaves the canonical ref equal to the origin and the thread branch
  containing both commits. `pot status` reports the thread behind by 0.
- Same-line conflict: update exits non-zero, names the repo, leaves the
  worktree mid-rebase, and `git rebase --abort` restores it.
- Dirty worktree: update exits non-zero and the canonical ref does not move.
- Dry run: prints the fetch and rebase commands and moves no canonical or
  thread ref.

The prior art is the existing fake-runner tests for `up`, `clean`, and
`status`, and the real-git end-to-end script.

## Documentation and release

- [README.md](../../../README.md): add `update` to the command table and
  mention it next to `up` and `down`.
- [docs/design.md](../../../docs/design.md): add the command to the CLI block,
  a bullet for its behavior, and the fetch, merge, and rebase calls to the
  subprocess contracts. Extend the canonical-clone invariant: pot never
  rewrites a canonical clone that has local work.
- [CHANGELOG.md](../../../CHANGELOG.md): `Unreleased` → `Added`.
- A new command is a feature, so the next minor release (0.4.0) carries it
  through the existing cram release. The implementation MR does not bump
  `Cargo.toml` or `cram.toml`; the release commit does.

## Out of scope

- Autostash, auto-commit, or auto-abort of dirty worktrees.
- Running `pot down` automatically; the user stops the stack, update does not.
- Starting devenv after the update; the downstream sequence stays `pot down`,
  `pot update`, `pot up`.
- Creating or removing thread worktrees, or updating a thread's repo set.
- Merging a thread back (`wt step push`, MRs, and humans own that).
- Pushing branches or tags, submodules, LFS, and multi-remote support.
- A `--base` override, and remembering the create-time base per thread.
- Fetching branches other than `<ref>`.
- Updating threads of another profile, or repos outside the profile.
- Bumping the version or cutting the release.

## Further notes

Rejected alternatives:

- `reset --hard origin/<ref>` is what the copied loop does. It destroys local
  commits and a dirty tree in the canonical clone, so update refuses instead.
- `--autostash` hides the thread's working tree from `pot status` until the
  rebase finishes. The user's files are the user's work; update refuses a dirty
  worktree.
- `git fetch origin <ref>:<ref>` cannot update a branch that is checked out, so
  it does not replace the fetch plus fast-forward pair.

Downstream, not this repo: once released, `slopkit/chat-stack` replaces its
Upgrade-pins loop with `pot down analytics && pot update analytics && pot up
analytics`.

Questions that need an answer before the plan is written:

1. Default scope: every thread of the profile (proposed), or only the thread
   containing the current directory or named after the profile, with `--all`
   for the rest? Multiple threads are the reason pot exists, but replaying all
   of them can surprise a user with two active tasks.
2. Command name: `update` (proposed), or `pull`, `sync`, or `pins`? `update`
   can read as updating pot itself.
