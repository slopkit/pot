# Pull canonical clones and replay threads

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

One command with four forms:

```
pot pull                     # pick repositories from a short list
pot pull <profile>           # every repo in the profile
pot pull <profile> <repo>    # one repo in the profile
pot pull --all               # every repo in the manifest
```

`pull` moves the selected canonical clones to their latest `ref`, then replays
the thread worktrees that use those repos. It refuses rather than overwrite
local work. It does not start or stop devenv, create or remove worktrees, or
push anything. It uses git only, so it does not need worktrunk.

## Delivery shape

- Size: medium
- Shape: single-task
- Rationale: one command with one end-to-end behaviour and one picker. An epic
  would have exactly one child, so the split is one task that carries the code,
  tests, and docs.

## User stories

1. As a stack owner, I want one `pull` command that moves selected repos to the
   latest base ref, so I stop copying a shell loop into every stack.
2. As a thread owner, I want every thread that uses a pulled repo replayed onto
   the new base, so no thread is left on a mixed set of bases.
3. As an operator, I want to pick repos from a short list, or name one in a
   script, so I can pull one repo, a profile, or the whole stack.
4. As an operator, I want a dry run and a refusal on dirty or running state, so
   I can see what would change before it does.

## Implementation decisions

### Command forms

- `pot pull` with no profile, repo, or `--all` opens the picker described
  below. The picker needs a terminal on stdin.
- `pot pull <profile>` selects every repo the profile lists, in profile order.
- `pot pull <profile> <repo>` selects that repo when the profile lists it.
  Otherwise the command exits 2 before touching anything.
- `pot pull --all` selects every repo in the manifest, in manifest order.
- `--all` conflicts with a profile or a repo. A repo without a profile is a
  usage error. Clap reports both with exit 2.
- `--dry-run` works with every form, including the picker.

### Repos select threads, not the other way around

The profile argument chooses a repo set. It does not choose threads. Once a
selected canonical clone moves, every thread that uses that repo must replay,
or it stays on a mixed set of bases. So thread selection follows the selected
repos, not the profile marker alone.

Example: `pot pull chat api` replays `api` in every thread whose profile still
lists `api`, including threads of another profile. A thread that does not use
`api` is not touched.

### Selecting threads

- Threads are the directories under `threads/` that have a
  `.pot/threads/<thread>/profile` marker, sorted by name.
- A thread with no marker is skipped with a warning. Update cannot tell which
  profile owns it.
- A thread whose marker names a profile that is no longer in the manifest is
  skipped with a warning. Clean it or restore the profile first.
- A selected repo is replayed in a thread only when that thread's profile lists
  the repo. A worktree for a repo the profile no longer lists is stale; leave
  it alone.
- A selected repo that is missing from a thread whose profile lists it gets one
  warning. The thread is incomplete; `pot up` creates the missing worktree.
- If a thread uses none of the selected repos, it is skipped before any check.

This keeps the command coherent for `--all` and the picker. A picked subset
replays only those repos, in every thread that expects them.

### The picker

A plain numbered checklist, not an arrow-key TUI. No new dependency:

```
Select repositories to pull:
  1) [x] ALL
  2) [x] api
  3) [x] web
Toggle numbers (space or comma separated), Enter to confirm:
```

- Every repo starts selected, so Enter pulls the whole stack.
- `ALL` is a convenience row. Toggling it selects or clears every repo.
  Toggling one repo off clears `ALL`; toggling the last missing repo on sets
  `ALL` again. The display stays consistent after each input line.
- One line is read at a time. A blank line confirms. Invalid numbers print a
  warning and prompt again. EOF cancels with exit 0 and moves no ref.
- Confirming with nothing selected prints `nothing selected` and exits 0
  without moving a ref.
- The no-argument form requires a terminal on stdin. A pipe or CI job gets exit
  2 with a hint to pass a profile, a profile and repo, or `--all`.
- The toggle logic is a pure function over the repo list and input lines, so
  tests do not need a terminal.

### Preflight

Before any ref moves, update validates every thread that uses a selected repo.

1. Refuse a thread whose devenv process manager is still running. Reuse the
   read-only check `clean` already does, using the profile named by the thread
   marker: run `devenv --from path:<profile> processes list` in
   `.pot/threads/<thread>`. Exit 0 means running, so stop with
   `thread '<t>' is still running; stop it with pot down <profile>`. When
   devenv is not installed, skip the check, as `clean` does. The shared helper
   takes the action word so pull says "before pulling" and clean keeps "before
   cleaning".
2. For each selected repo the thread's profile lists:
   - A missing worktree is one warning and a skip for this thread.
   - A worktree already mid-rebase stops the command. A previous failed run
     leaves `.git/rebase-merge` or `.git/rebase-apply`; detect it and print
     `git -C <path> rebase --continue` / `--abort`.
   - A dirty worktree stops the command. Run
     `git -C <worktree> status --porcelain`; any output is dirty. Stop on the
     first thread with dirty worktrees, naming every dirty selected repo in
     that thread. No `--autostash`: a stash conflict would leave a state `pot
     status` cannot show, and the thread's files are the user's work.
3. A dirty or running worktree for an unselected repo does not block the pull.

Preflight is read-only, so `--dry-run` runs it too. A dry run fails on the same
dirty, running, or mid-rebase state the real run would refuse.

### Phase 1: move the pins

For each selected repo in selection order:

1. Ensure the canonical clone exists, using the same ensure-clone step `up` and
   `clone` run. `pull` on a fresh stack therefore bootstraps it.
2. Resolve `<ref>` as the repo's `ref`, falling back to
   `[stack].default_branch`. The manifest loader already resolves this into
   each repo's base ref.
3. Check the clone's HEAD is `<ref>`. A clone on another branch or a detached
   HEAD stops the command with the repo name and a hint to switch the canonical
   clone first. The one exception is a clone that this run just created: its
   HEAD is the remote's default branch, so pull checks out `<ref>` from
   `origin/<ref>` before continuing. pot does not switch a pre-existing clone.
4. Check the tree is clean with `git -C <clone> status --porcelain`. Any output
   stops the command. No reset, no checkout.
5. Fetch the base branch: `git -C <clone> fetch origin <ref>`. A fetch failure
   stops with the repo name and git's stderr.
6. Refuse a local `<ref>` with commits not on `origin/<ref>`:
   `git -C <clone> rev-list --count origin/<ref>..<ref>`. This catches both a
   diverged ref and a ref that is ahead only. `merge --ff-only` alone would not
   catch the ahead-only case, because it reports "Already up to date" and
   leaves the ref alone. Stop with the repo and commit count, and hint to move
   the commits into a thread or reset the clone deliberately.
7. Fast-forward: `git -C <clone> merge --ff-only origin/<ref>`. This cannot
   create a merge commit and cannot lose a commit. A failure stops with the
   repo name, the command, and git's stderr.

`git fetch origin <ref>:<ref>` is not used because git refuses to update a
branch that is checked out, and the clone's HEAD is `<ref>`.

Fetch and fast-forward every selected repo before any thread is replayed. If
one repo fails, no thread is rebased, so a thread never sits on a mixed set of
bases. Pins updated for earlier repos are kept; a retry is a no-op for them.

A dry run prints `git clone` for a missing clone, then the checkout, fetch, and
merge it would run. It runs no mutating command. For an existing clone it still
runs the read-only HEAD, clean, and local-commit checks, so a dry run fails
where the real run would.

### Phase 2: replay the threads

For every thread that uses a selected repo, sorted, and every selected repo in
selection order that the thread's profile lists:

1. Skip a repo whose worktree was missing in preflight, with the warning
   already recorded.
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

- Progress uses the existing phase lines: one per selected repo in phase 1, one
  per thread/repo in phase 2, then a summary
  (`3 pins updated, 1 already current, 2 threads replayed`).
- A repo counts as updated when its local `<ref>` moved. A thread counts as
  replayed when at least one of its repos ran a rebase, including a no-op
  rebase.
- A successful run with no thread using a selected repo prints the pin summary
  and `no threads to replay`.
- A cancelled or empty picker prints `nothing selected` and exits 0 without a
  summary that claims work happened.
- A dry run prints the commands and does not print a summary that claims they
  ran.
- On failure, print the repo or thread that failed, the command, and the stderr
  tail. Say what was already done. Do not print the success summary.

### Shared pieces

- A new pull module next to the existing up and clean modules, with selection
  and plan construction for repos and the threads that use them.
- Argument assembly grows helpers for `fetch`, `merge --ff-only`, `rebase`, and
  the read-only `rev-parse`, `status --porcelain`, `rev-list --count`, and
  `rev-parse --git-path` calls. They live beside the existing switch, list, and
  remove argv.
- The CLI gains the four pull forms and dispatch. The picker's toggle logic is
  a pure function, separate from terminal I/O.
- The running-stack check moves out of clean into a shared helper so pull and
  clean cannot drift.
- No manifest change, no new config key, no state file. `pot.toml` stays as it
  is.

## Edge cases

| Situation | Behavior |
|---|---|
| No arguments, stdin is not a terminal | Exit 2 with a hint to pass a profile, a profile and repo, or `--all`. |
| Picker confirmed with nothing selected, or EOF | Exit 0, `nothing selected`, no refs moved. |
| `--all` with a profile or repo | Clap usage error, exit 2. |
| Repo without a profile | Clap usage error, exit 2. |
| Repo not listed by the profile | Exit 2 before touching anything. |
| Canonical clone missing | Clone it first, then check out, fetch, and fast-forward. |
| Canonical clone dirty, or HEAD is not `<ref>` | Stop with the repo name; no reset, no checkout. A clone created by this run may switch to `<ref>`. |
| Canonical `<ref>` ahead of or diverged from `origin/<ref>` | Stop with the repo and commit count; hint to move the commits into a thread or reset the clone deliberately. |
| `origin` removed or renamed | Fetch fails; stop with git's message and the repo name. |
| `ref` names a tag or a commit | Out of scope: `ref` is documented as a branch; `origin/<ref>` assumes a remote branch. |
| Selected repo is in no thread | Update the pin and print that there was nothing to replay. |
| Thread has no profile marker | Warn and skip the thread. |
| Thread marker names a profile not in the manifest | Warn and skip the thread. |
| Thread's profile does not list a selected repo | Skip that repo for that thread, even if a stale worktree exists. |
| Selected repo missing from a thread whose profile lists it | Warn and skip that repo for that thread; `pot up` creates the worktree. |
| Thread worktree dirty | Stop during preflight, before any ref moves. Only selected repos are checked. |
| Thread already mid-rebase | Stop during preflight with continue/abort hints. |
| Rebase conflict | Stop, name thread/repo/path, hint `--continue` / `--abort`, report what was replayed. |
| Thread still running | Stop during preflight; hint `pot down`. |
| Submodules / LFS | Out of scope; pot does not recurse or pull LFS. |

## Testing decisions

Unit and integration tests use the existing subprocess seam: fake executables
selected with `POT_GIT`, `POT_DEVENV`, and `POT_WT`, recording argv. The fake
git used by the test harness currently knows only `--version`. Extend it with
the same environment knobs the fake worktrunk has, for the HEAD ref, porcelain
status, local commit count, rebase-in-progress path, and per-subcommand exit
status. Tests then assert the exact argv and order, not just the exit code.

Cover at this seam:

- Command forms: profile selects profile repos in order; profile plus repo
  selects one; a repo outside the profile exits 2; `--all` selects every
  manifest repo; `--all` with a profile exits 2; no arguments without a
  terminal exits 2.
- Picker logic as a pure function: blank line confirms the default all; one
  number toggles one repo; `ALL` selects and clears everything; invalid input
  re-prompts; empty selection and EOF return no repos.
- Thread selection: markers for the thread's profile, missing marker warned,
  unknown profile warned, repo not in the thread's profile skipped, missing
  worktree warned, thread using no selected repo skipped.
- Phase 1 order and argv: selection order, repo `ref` then
  `[stack].default_branch`, fetch, local-commit refusal, fast-forward.
- Preflight refusals: dirty selected worktree stops before any pin command,
  dirty unselected worktree is ignored, running thread, mid-rebase worktree.
- Phase 2: rebase uses the local ref, missing worktree warning, conflict stops
  and names thread/repo/path.
- Dry run: prints commands, runs no mutating git command, still fails on a
  dirty selected worktree or clone.
- Exit codes: 0, 1, and 2 for the usage errors.

End to end, against local origins, no network. Extend the existing end-to-end
script after `pot down` and before `pot clean`:

- Advance one origin and add a commit on the thread. `pot pull chat` leaves
  both canonical refs equal to their origins and the thread branches containing
  both commits. `pot status` reports the thread behind by 0.
- `pot pull chat a` moves only repo `a`; repo `b` stays where it was, and only
  the `a` worktree is replayed.
- Same-line conflict in `a`: pull exits non-zero, names the repo, leaves the
  worktree mid-rebase, and `git rebase --abort` restores it.
- Dirty `a` worktree: pull exits non-zero and the canonical `a` ref does not
  move. A dirty `b` worktree does not block `pot pull chat a`.
- Dry run: prints the fetch and rebase commands and moves no canonical or
  thread ref.

The prior art is the existing fake-runner tests for `up`, `clean`, and
`status`, and the real-git end-to-end script.

## Documentation and release

- [README.md](../../../README.md): add `pull` to the command table and mention
  the picker, `--all`, and the profile/repo forms.
- [docs/design.md](../../../docs/design.md): add the command to the CLI block,
  a bullet for its behavior, and the fetch, merge, and rebase calls to the
  subprocess contracts. Extend the canonical-clone invariant: pot never
  rewrites a canonical clone that has local work.
- [CHANGELOG.md](../../../CHANGELOG.md): `Unreleased` → `Added`.
- A new command is a feature, so the next minor release (0.4.0) carries it
  through the existing cram release. The implementation MR does not bump
  `Cargo.toml` or `cram.toml`; the release commit does.

## Out of scope

- An arrow-key TUI picker. The checklist reads one line at a time.
- Autostash, auto-commit, or auto-abort of dirty worktrees.
- Running `pot down` automatically; the user stops the stack, pull does not.
- Starting devenv after the pull; the downstream sequence stays `pot down`,
  `pot pull`, `pot up`.
- Creating or removing thread worktrees, or updating a thread's repo set.
- Merging a thread back (`wt step push`, MRs, and humans own that).
- Pushing branches or tags, submodules, LFS, and multi-remote support.
- A `--base` override, and remembering the create-time base per thread.
- Fetching branches other than `<ref>`.
- Pulling a repo outside the manifest, or a repo outside the named profile.
- Bumping the version or cutting the release.

## Further notes

Rejected alternatives:

- `reset --hard origin/<ref>` is what the copied loop does. It destroys local
  commits and a dirty tree in the canonical clone, so pull refuses instead.
- `--autostash` hides the thread's working tree from `pot status` until the
  rebase finishes. The user's files are the user's work; pull refuses a dirty
  worktree.
- `git fetch origin <ref>:<ref>` cannot update a branch that is checked out, so
  it does not replace the fetch plus fast-forward pair.
- The earlier `pot update <profile> --thread` shape selected threads. A repo is
  shared by threads, so selecting repos and replaying every thread that uses
  them avoids leaving a thread on an old base.

Downstream, not this repo: once released, `slopkit/chat-stack` replaces its
Upgrade-pins loop with `pot down analytics && pot pull analytics && pot up
analytics`.
