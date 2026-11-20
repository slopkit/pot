# Update canonical clones and replay threads

Status: draft (`kit::spec`). Scope: one new pot command that moves a stack to
its repos' latest base ref. `pot` already owns clones, worktrees, branches,
and thread projects; it does not own the one remaining lifecycle step, so
every stack invents a script for it.

## Problem

`pot` keeps a canonical clone per repo under `repos/<name>` (or the
manifest's `clone`) and branches one worktree per thread from each clone.
Nothing in pot ever fetches:

- `clone` runs `git clone <url> <path>` only when the checkout is missing.
- `up` resumes an existing thread branch with `wt switch <branch>` and does
  not read `--base` unless it creates the branch.
- `status`, `down`, `clean`, `ci`, `doctor`, and `ls` never move a ref.

So the canonical clones stay at the SHA they were cloned at, and a thread
stays based on whatever `ref` was current when it started. The only way to
pick up upstream work is a hand-written loop. `slopkit/chat-stack` ships one
today (`docs/analytics-stack.md` → Upgrade pins):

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

This is the one place where "pot owns the thread layout" is not true: the
pins are pot's data, and updating them is pot's job.

## Proposal

Add one command:

```
pot update <profile> [--thread <THREAD>] [--dry-run]
```

`update` has two phases: move the profile's canonical clones to their latest
`ref`, then replay every existing thread of the profile onto the new base.

### Phase 1 — move the pins

For each repo in profile order:

1. Ensure the canonical clone exists (`clone::ensure_repo`, the same step `up`
   and `clone` run). `update` on a fresh stack therefore bootstraps it.
2. Fetch the base branch from the clone's `origin`:
   `git -C <clone> fetch origin <ref>`, where `<ref>` is
   `[repos.<name>].ref`, falling back to `[stack].default_branch` (the same
   resolution `plan::thread_plan` uses for `base`).
3. Fast-forward the local `<ref>`:
   `git -C <clone> merge --ff-only origin/<ref>`.

Why `merge --ff-only` and not `reset --hard`:

- A canonical clone is not a scratch directory. If someone has commits or a
  dirty tree there, `update` must stop and say so, not delete the work.
- `merge --ff-only` cannot create a merge commit and cannot lose a commit. A
  diverged clone fails with git's own message, which pot wraps with the repo
  name and the fixing hint.
- `git fetch origin <ref>:<ref>` is not an option because git refuses to
  update a branch that is checked out.

Before merging, pot checks that the clone's HEAD is `<ref>` and the tree is
clean. A clone on another branch or a detached HEAD stops the command with a
hint to fix the canonical clone first; pot does not guess which branch the
user meant.

Fetch and fast-forward every repo before any thread is replayed. If one repo
fails, no thread is rebased, so a thread never sits on a mixed set of bases.
Pins updated for earlier repos are kept; a retry is a no-op for them.

### Phase 2 — replay the threads

A thread belongs to the profile that created it through the marker
`.pot/threads/<thread>/profile` (written by `up::prepare_project`). `update`
reads those markers; it does not infer a profile from directory names.

For every thread of the profile, sorted, and every repo in profile order:

1. Skip a repo whose worktree is missing under `threads/<thread>/<repo>` with
   a warning. A repo dropped from the profile leaves a stale worktree; it is
   not update's job to delete it.
2. Refuse a dirty worktree. No `--autostash`: a stash conflict would leave a
   state `pot status` cannot show, and the thread's files are the user's work.
3. Replay the thread branch:
   `git -C <worktree> rebase <ref>` (the local ref just fast-forwarded in
   phase 1). The branch name is whatever the thread was created with
   (`stack/<thread>` by default); pot never renames it.

The rebase target is the manifest's `ref`, not a per-thread record. pot does
not store the create-time `--base`, so a thread started with `--base
some-other-ref` is replayed onto the manifest base. Document that; do not add
state to remember it.

Before any rebase, refuse a thread whose devenv process manager is still
running. Reuse the check `clean` already does: run
`devenv --from path:<profile> processes list` in `.pot/threads/<thread>`;
exit 0 means running, so stop with
``thread '<t>' is still running; stop it with `pot down <profile> --thread <t>` ``.
When `devenv` is not installed, skip the check, as `clean` does.

On a rebase conflict, stop at the first one and print the thread, repo, and
worktree path with `git -C <path> rebase --continue` / `--abort`. Do not
continue with other threads and do not silently leave a mid-rebase worktree
out of the summary.

### Selection and reporting

- `--thread <t>` updates the pins and only that thread. The thread must carry
  a `.pot/threads/<t>/profile` marker naming this profile, or pot errors
  (unknown thread / wrong profile). Default: every thread of the profile.
- `--dry-run` prints the clone, fetch, merge, and rebase commands without
  running a mutating command. The read-only running-stack check may still
  run, as `clean --dry-run` does.
- Progress uses the existing phase lines: one per repo in phase 1, one per
  thread/repo in phase 2, then a summary (`3 pins updated, 1 thread
  replayed`).
- Exit codes match the rest of the CLI: 0 done, 1 a git or state failure,
  2 usage/manifest errors (clap and `ConfigError` already handle 2).

### Implementation shape

A new `src/update.rs` next to `up.rs`/`clean.rs`, with:

- `update_argv` helpers in `argv.rs` for `fetch`, `merge --ff-only <ref>`,
  and `rebase <ref>` (the same place the switch/list argv live).
- Plan construction in `plan.rs` or in `update.rs`: repos in profile order,
  thread names from `thread::names` filtered by the profile marker.
- `Command::Update` in `cli.rs`, dispatch in `main.rs`.
- `ensure_not_running` in `clean.rs` moves to a shared helper (e.g.
  `thread::ensure_not_running`) instead of being duplicated.
- No manifest change, no new config key, no state file. `pot.toml` stays as
  it is.

## Edge cases

| Situation | Behavior |
|---|---|
| Canonical clone missing | Clone it first, then update (same as `up`). |
| Canonical clone dirty, or HEAD is not `<ref>` | Stop with the repo name; no reset, no checkout. |
| Canonical `<ref>` diverged from `origin/<ref>` | Stop; hint to move the commits into a thread or reset the clone deliberately. |
| No threads of the profile | Update the pins, print that there was nothing to replay, exit 0. |
| Repo missing from a thread's directory | Warn and skip that repo for that thread. |
| Thread worktree dirty | Stop before rebasing it. |
| Rebase conflict | Stop, name thread/repo/path, hint `--continue` / `--abort`. |
| Thread still running | Stop before any rebase; hint `pot down`. |
| `--thread` names a thread of another profile | Error; do not touch it. |
| `ref` names a tag or a commit | Out of scope: `ref` is documented as a branch; `origin/<ref>` assumes a remote branch. |
| `origin` removed or renamed | `fetch` fails; stop with git's message and the repo name. |
| Submodules / LFS | Out of scope; pot does not recurse or pull LFS. |

## Tests

Unit (`cargo test`), with the fake `Runner`:

- Plan order: profile repo order; `<ref>` resolves from `[repos.<name>].ref`
  then `[stack].default_branch`.
- Thread selection: markers for this profile only; `--thread` accepted for
  this profile and rejected for another.
- Command argv: `fetch origin <ref>`, `merge --ff-only origin/<ref>`,
  `rebase <ref>`.
- Refusals: dirty canonical clone, wrong HEAD, dirty worktree, running
  thread, conflict exit status.
- `--dry-run`: prints commands, runs no mutating command.

End to end (`tests/e2e.sh`), against local bare origins, no network:

- After `pot up`, commit on a thread, advance the origin by one commit,
  `pot down`, `pot update chat --thread e2e`; assert the canonical `<ref>`
  equals the origin, the thread branch contains both commits, and
  `pot status` reports no divergence.
- Same-line conflict: `pot update` exits non-zero, names the repo, the
  worktree is mid-rebase, and `git rebase --abort` restores it.
- Dirty worktree: `pot update` refuses before changing any ref.
- `--dry-run`: no canonical or thread ref moves.

## Docs and release

- `README.md`: add `update` to the command table and mention it next to
  `up`/`down`.
- `docs/design.md`: add `pot update <profile> [--thread <t>] [--dry-run]` to
  the CLI block, a bullet for its behavior, and one subprocess-list entry
  (`fetch`, `merge --ff-only`, `rebase`). Add the invariant: pot never
  rewrites a canonical clone that has local work.
- `CHANGELOG.md`: `Unreleased` → `Added`.
- Release: a new command is a feature, so the next minor (0.4.0) carries it
  through the existing cram release. The implementation MR does not bump
  `Cargo.toml` or `cram.toml`; the release commit does.
- Downstream (not this repo): once released, `slopkit/chat-stack` replaces
  its Upgrade-pins loop with `pot down analytics && pot update analytics &&
  pot up analytics`.

## Out of scope

- Autostash, auto-commit, or auto-abort of dirty worktrees.
- Running `pot down` automatically; the user stops the stack, update does not.
- Merging a thread back (`wt step push`, MRs, and humans own that).
- Pushing branches or tags, submodules, LFS, and multi-remote support.
- A `--base` override, and remembering the create-time base per thread.
- Updating threads of another profile, or repos outside the profile.
- Bumping the version or cutting the release.

## Open questions

1. Default scope: every thread of the profile (proposed) or only the
   profile-named/current thread, with `--all` for the rest? Multiple threads
   are the reason pot exists, but replaying all of them can surprise a user
   with two active tasks.
2. Command name: `update` (proposed) vs. `pull`, `sync`, or `pins`.
3. On conflict, stop at the first (proposed) or keep going and report a list?
4. Should dirty worktrees get an opt-in `--autostash`, or stay refused?
5. Should `update` also fetch branches other than `<ref>` so `--base`
   threads remain replayable? Proposed: no; the manifest ref is the base.
