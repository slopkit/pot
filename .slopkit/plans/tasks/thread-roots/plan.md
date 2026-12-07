---
title: "One thread per thread root, and pot migrate"
status: "status::draft"
kind: task
---
# Each thread gets its own checkout of the stack; `threads/` goes away

**Outcome:** every thread lives in its own thread root: a linked worktree of
the stack repo, holding `pot.toml`, `profiles/`, `repos/<name>` (the thread's
worktrees), and `.pot/` (its devenv project). The primary checkout keeps the
canonical clones and may hold one thread of its own. pot adopts thread roots
made by T3 or by hand, and `pot migrate` moves existing `threads/<thread>`
layouts across without renaming a branch or losing a change.
**Decision record:** [ADR 0002](../../../../docs/adr/0002-one-thread-per-thread-root.md).
**Vocabulary:** [GLOSSARY.md](../../../../GLOSSARY.md) (Thread root, Primary
checkout, Thread branch, Canonical clone).

## Problem and evidence

- Every thread sits under one root: `src/plan.rs:70` builds
  `threads/<thread>/<repo>` and `src/plan.rs:75` builds `.pot/threads/<thread>`.
  An agent started at the stack root, to read `pot.toml` and `profiles/`, sees
  every thread's worktrees and devenv state. Started inside `threads/<t>/`, it
  reaches the others through `..`.
- Stack files are shared: a profile edit made for one thread changes every
  running thread at once.
- T3 already works around this. Each T3 thread is a worktree of the pot-stack
  repo with `repos/*` as worktrees on the T3 branch
  (`~/.t3/worktrees/pot-stack/t3-76a173d3…`). Where `pot up` then ran inside a
  T3 worktree (`wito-e5efa178…`), it created a second layer under
  `threads/dev/`, and because that root had no `repos/cram`, it cloned a second
  canonical `cram` there.
- `src/pull.rs:381` refuses a canonical clone that is not on its `ref`, so the
  canonical clones cannot carry a thread today.

## In scope

- **Manifest.** `[stack].threads_dir`, default `../<root name>.threads`,
  relative to the stack root. It is the one path allowed to contain `..`, and it
  must resolve outside the primary checkout (exit 2 otherwise).
- **Discovery.** From any thread root or the primary checkout:
  - the stack repo's worktree registry, read from disk (`.git`, `commondir`,
    `worktrees/<id>/gitdir` and `HEAD`), gives the primary checkout and every
    thread root without a subprocess;
  - a thread root's thread is its `repos/<name>` worktrees plus `.pot/`;
  - the primary checkout holds a thread when `.pot/profile` exists (a clone
    on another branch alone is not a thread: it may be a user's hand switch);
  - canonical clones always resolve to the primary checkout's `repos/<name>`
    (the manifest `clone` path, read there);
  - a stack root that is not a git repo is the primary checkout with no
    thread roots.
- **Thread identity.**
  - A thread's name is its root's directory name.
  - Its branch is `--branch`, else the one its repo worktrees share (a root
    whose repos are on different branches is an error naming each), else the
    thread root's branch when it is not the default branch and the root is not
    the primary checkout, else `stack/<thread>`.
- **`pot new <thread> [--branch <b>] [--base <ref>] [--dry-run]`.**
  `git worktree add -b stack/<thread> <threads_dir>/<thread> HEAD` on the stack
  repo, then the same steps as `up` up to devenv: repo worktrees, seed copy.
  Prints the thread root path. Refuses an existing thread name.
- **`pot up <profile>`** in a thread root or the primary checkout: create
  missing `repos/<name>` worktrees from the canonical clones (in the primary
  checkout, `git switch [-c] <branch>` in the clone instead), seed, write
  `.pot/profile`, then devenv from `<root>/.pot` with the existing
  `-o <repo> path:<root>/repos/<repo>` overrides. `--thread <t>` from any root:
  `pot new` when `<t>` does not exist, then `up` in that root.
- **`pot down`, `status`, `ls`** read threads from discovery. No argument
  means the thread of the current root; `status` from the primary checkout with
  no thread of its own reports every thread.
- **`pot clean <thread>`.** Same refusals as now (dirty, ahead, running,
  stray). A thread root: remove each repo worktree and branch, then
  `git worktree remove` the root and `branch -D` its branch when that branch is
  merged into the stack's default branch (kept with a note otherwise). The
  primary checkout's thread: `git switch <ref>` in each clone, delete the thread
  branch, remove `.pot/`.
- **`pot pull`.** Phase 1 fast-forwards `<ref>` with `merge --ff-only` when the
  clone is on `<ref>`, else `fetch origin <ref>` then
  `fetch . origin/<ref>:<ref>` (fast-forward only; git refuses it while
  `<ref>` is checked out anywhere). A detached clone stops the run. The dirty-clone refusal
  applies only when the clone is on `<ref>`. Phase 2 replays every discovered
  thread, the primary checkout's included, with today's preflight.
- **Seeding.** `copy_ignored_from` names a thread, found through discovery; the
  primary checkout's thread is named like any other. Unset still means no copy.
- **`pot clone`** always clones into the primary checkout.
- **`pot migrate [--dry-run] [--keep <thread>]`**, from any root:
  1. Find every root through discovery and every legacy `threads/<t>/` and
     `.pot/threads/<t>/` in each.
  2. Read-only preflight. Stop on a running thread, a worktree mid-rebase or
     holding submodules (`git worktree move` refuses those), a canonical clone
     outside the primary checkout whose repo the primary checkout also clones,
     and a target path that already exists. Dirty worktrees are moved as they
     are.
  3. Move a canonical clone found outside the primary checkout into its
     `repos/<name>`, then `git worktree repair` its worktrees.
  4. Pick each thread's target root: a root with one legacy thread and no repo
     worktrees of its own becomes that thread's root in place; in a root with
     several, `--keep` names the one that stays (exit 2 without it) and each
     other thread gets `git worktree add -b stack/<t> <threads_dir>/<t> HEAD`
     on the stack repo. The primary checkout's kept thread becomes its own
     thread: its repo worktrees are removed after their branches are checked
     out in the canonical clones (refused when a clone is dirty).
  5. `git worktree move threads/<t>/<repo> <root>/repos/<repo>` per repo.
     Branch names are kept.
  6. Move `.pot/threads/<t>/{profile,devenv.lock,.devenv/state}` to
     `<root>/.pot/`; leave the rest of `.devenv/` to be rebuilt.
  7. Remove the empty `threads/` and `.pot/threads/`.
  `--dry-run` prints every command and move, as `clean` and `pull` do.
- **Doctor.** Report the stack repo (or its absence), `threads_dir`, and any
  legacy `threads/` with a `pot migrate` hint. Other commands refuse a legacy
  layout with the same hint.
- **Tests** at the existing seams: manifest unit tests for `threads_dir`;
  discovery over real git stacks (thread roots, primary thread, foreign roots
  made with plain `git worktree add`); `new`, `up`, `clean`, `pull` with the
  primary thread; `migrate` over fixtures that mirror `wito-e5efa178`
  (one thread in place, a stray canonical clone) and a multi-thread primary.
- **Docs.** `docs/design.md` invariants 2–4, manifest, CLI and subprocess
  contracts; README layout and quick start; CHANGELOG under Unreleased;
  `tests/e2e.sh` on the new layout.

## Out of scope

- Any sandbox or confinement (ADR 0002).
- The pot-stack profile change: `profiles/dev/devenv.nix:12` derives the thread
  from `.pot/threads/<thread>`; it needs a separate commit in the stack repo so
  repos resolve to `<root>/repos/<name>`.
- Deleting the old stack-root branches of migrated T3 worktrees; T3 owns those.

## Risks and unknowns

- `git worktree move` across filesystems: git renames, so a `threads_dir` on
  another filesystem would fail mid-migration. Preflight checks the device of
  each source and target.
- Moving `.devenv/state` keeps data but not absolute paths baked into it (for
  example the cram release's site URL); the profile already rebuilds those on
  the next start.
- T3 may recreate `repos/*` in a root pot already filled. Adoption must treat a
  registered worktree on the thread branch as present, not as a conflict.
- Discovery reads the registry from disk, so it adds no subprocess.

## Approach

One MR, commits green at each step:

1. ADR 0002, glossary, this plan (on this branch).
2. `threads_dir` in the manifest; discovery module (`src/layout.rs`).
3. Port `plan`, `up`, `down`, `status`, `ls` to thread roots; delete the
   `threads/` paths in `plan.rs`, `thread.rs`, `ls.rs`.
4. `pot new` and `up --thread`.
5. Primary-checkout thread: `up` by switching clones, `pull` fetching
   `<ref>:<ref>`, `clean` switching back.
6. `clean` for thread roots.
7. `pot migrate`, then the legacy-layout refusal and doctor checks.
8. Docs, CHANGELOG, e2e.

## Acceptance criteria

- `pot new x` makes `<threads_dir>/x` with `pot.toml`, `profiles/`, and
  `repos/<name>` on `stack/x`; `pot up dev` there runs devenv from
  `<threads_dir>/x/.pot`. Nothing appears under the primary checkout.
- A stack worktree made with plain `git worktree add` and a T3-made one with
  `repos/*` already on its branch are listed by `pot ls` and run by `pot up`
  without creating a second worktree.
- `pot up dev` in the primary checkout puts the canonical clones on
  `stack/<name>`; `pot pull` still fast-forwards their `ref` and rebases them;
  `pot clean <name>` returns them to `ref`.
- `pot migrate` on a copy of `wito-e5efa178` moves `threads/dev/*` to
  `repos/*` on `stack/dev`, moves the stray `cram` clone to the primary
  checkout, keeps `analytics`'s 5 and `pot-website`'s 1 commits ahead, and keeps
  `.devenv/state`. `--dry-run` changes nothing.
- Every command except `migrate` and `doctor` refuses a root with `threads/`,
  naming `pot migrate`.

## Proof

- `cargo test --locked`, `cargo clippy --all-targets -- -D warnings`,
  `cargo fmt --check`.
- `tests/e2e.sh` on the new layout: two thread roots running at once, curl both.
- `pot migrate` run for real on this machine's pot-stack, then `pot status`
  showing each thread with the same branches and ahead counts as before.

## Open decisions

None blocking. Chosen without asking, easy to revisit: the `threads_dir`
default, thread name = root directory name, and the default branch for a thread
with no repo worktrees yet.
