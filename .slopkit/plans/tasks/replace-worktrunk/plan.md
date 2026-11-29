---
title: "Replace worktrunk with git, link git-twig as a crate"
status: "status::draft"
kind: task
---
# pot owns its worktrees through git; worktrunk leaves the stack

**Outcome:** pot creates, inspects, removes, and seeds thread worktrees with the
`git` executable and its own copy code. git-twig runs from inside pot. The
released artifact no longer carries `wt` or a separate `git-twig` binary, and
`pot clean` removes a thread whose work was squash-merged without `--force`.
**Decision record:** [ADR 0001](../../../../docs/adr/0001-pot-owns-worktrees-through-git.md).
**Vocabulary:** [GLOSSARY.md](../../../../GLOSSARY.md) (Dirty, Merged, Ahead,
Seed thread, Worktree backend).

## Problem and evidence

pot uses five worktrunk commands and nothing else: `switch`, `list`, `remove`,
and `step copy-ignored` ([src/argv.rs](../../../../src/argv.rs)), plus creation
through git-twig for the twig backend. Around them it carries code that exists
only to control worktrunk:

- `WORKTRUNK_CONFIG_PATH` on every call (design invariant 7) and a
  `--config-set 'worktree-path = …'` override on every switch.
- A schema check for `wt list` JSON ([src/wt.rs](../../../../src/wt.rs)).
- A lookup of the seed thread's branch, needed only because `copy-ignored` takes
  branches, not paths ([src/up.rs](../../../../src/up.rs) `seed_branch`).

Worktrunk also decides each repo's default branch on its own. It may run
`git ls-remote` and then writes `worktrunk.default-branch` into the canonical
clone's git config (worktrunk `src/git/repository/config.rs`, `default_branch`).
Its `default_branch.ahead`, which `pot clean` uses to refuse unmerged work, is
measured against that branch rather than the manifest `ref`, and it is a raw
commit count. So a squash-merged thread needs `--force` today.

The `wt` binary is 28 MB of the release artifact. pot's twig resume path,
`git-twig new <path> <branch>`, is never copy-on-write: twig 0.5/0.6 only takes
its fast path for `-b` or `--detach` and hands everything else to
`git worktree add`.

## In scope

- **Worktree backend values.** `worktree_backend` accepts `"git"` (the new
  default) and `"twig"`. `"worktrunk"` is still accepted as `"git"` and prints
  one deprecation warning per run; the alias stays until 1.0. Unknown values
  stay exit 2, and the message lists `git` and `twig`.
- **A git worktree module** replacing `wt.rs` and the worktrunk JSON parsing in
  `thread.rs` and `up.rs`:
  - Inspect: `git -C <clone> worktree list --porcelain -z` gives each
    worktree's path, branch, and detached or prunable state.
  - Create: `git -C <clone> worktree add -b <branch> <path> <base>` for a new
    branch, `git -C <clone> worktree add <path> <branch>` for an existing local
    branch, chosen with `git -C <clone> show-ref --verify --quiet
    refs/heads/<branch>`. A worktree already registered at the planned path is
    reused without a call.
  - Remove: `git -C <clone> worktree remove --force <path>`, then
    `git -C <clone> branch -D -- <branch>` for an attached worktree. A
    registered worktree whose directory is gone is cleared with
    `git -C <clone> worktree prune`.
- **Thread state** computed per row from git, with the same `Row` fields and
  `--json` keys:
  - Dirty (glossary): `git -C <worktree> status --porcelain=v2 -z
    --untracked-files=normal --ignore-submodules=none`. Any change, conflict, or
    submodule entry with changes is dirty; ignored files are not.
  - Behind: `git -C <clone> rev-list --count <branch>..<ref>`, measured against
    the local `ref` in the canonical clone.
  - Merged and Ahead (glossary), using the local `ref`:
    1. With `n = rev-list --count <ref>..<branch>` and `n = 0`: Ahead is 0.
    2. If merging the branch tip into `ref` adds nothing, the branch is Merged
       and Ahead is 0. "Adds nothing" means `git merge-tree --write-tree <ref>
       <commit>` exits 0 and prints the tree of `<ref>^{tree}`.
    3. If merging the oldest branch commit adds something, Ahead is `n`.
    4. Otherwise, binary-search the branch's first-parent commits
       (`rev-list --reverse --first-parent <ref>..<branch>`) for the newest
       commit whose merge adds nothing; Ahead is the number of commits after it.
    The common cases (nothing ahead, fully merged, nothing merged) cost at most
    two `merge-tree` calls per repo.
  - `pot status` shows a merged worktree as `clean` with Ahead 0, and Dirty
    still wins. `pot clean` refuses only Ahead > 0, so a merged thread is
    removed without `--force`.
- **Twig as a crate.** Depend on `git-twig = "=0.6.0"`. A hidden subcommand,
  `pot __twig <args…>`, calls `git_twig::run(cwd, args)` and exits with its
  code. Creation runs it as a child through the existing `Runner`: by default
  `std::env::current_exe()`, overridden by `POT_TWIG` for tests. Output, the
  spinner, and `--quiet` then behave as for any other child. The argv is
  unchanged: `new -b <branch> <path> <base>` or `new <path> <branch>`.
- **Seed copy**, replacing `wt step copy-ignored`, one repo at a time, before
  devenv starts:
  - The source is `threads/<seed>/<repo>`. It must be a registered worktree of
    the same canonical clone (it appears in the clone's `worktree list`);
    otherwise warn and skip that repo. No branch lookup.
  - Candidates start as every entry from `git -C <source> ls-files -z -o -i
    --exclude-standard --directory`: ignored files, and folders git ignores as
    a whole.
  - When the source has a `.worktreeinclude`, pot's own rule narrows them. The
    file's lines (gitignore syntax: comments, `!` negation, `/` anchors, `**`)
    are built into a matcher with `ignore::gitignore::GitignoreBuilder`, and a
    match means "copy".
    - An ignored file is kept when it, or a folder above it, matches.
    - A wholly ignored folder is kept whole when it matches.
    - A wholly ignored folder that doesn't match is entered only when some
      non-negated line names a literal path inside it (for example
      `node_modules/.cache/`). Pot then walks that folder and applies the
      same matcher to each entry. Otherwise it is skipped without walking.
    - A `.worktreeinclude` that is not a readable UTF-8 regular file is a
      warning naming the repo, and nothing is copied for that repo.
  - Both paths then drop the profile's `copy_exclude` patterns, other VCS
    folders (`.bzr .hg .jj .pijul .sl .svn` and worktrunk's others), and any
    other worktree nested in the source.
  - Copy rules: walk directories without recursion; skip any destination entry
    that already exists; recreate symlinks as symlinks; refuse to create
    anything under a symlinked parent that leaves the destination root; skip a
    source file that vanishes mid-copy; give copied regular files the source's
    modification time; copy on a small fixed pool of threads; use
    `reflink_or_copy`.
  - Report files, bytes, and the reflinked/written split in the progress line.
    Any failure is a warning naming the repo, and the thread still starts cold.
- **Manifest key** `[profiles.<p>] copy_exclude = ["target/", …]`: optional,
  gitignore syntax relative to each repo root, applied in every repo of the
  profile, valid only with `copy_ignored_from`. Unknown-key strictness is
  unchanged.
- **Doctor.**
  - Drop the `wt` and `git-twig` probes.
  - Check git 2.38 or newer and name the fix. The `merge-tree` path fails with
    the same hint when git is older.
  - Warn when `.pot/worktrunk.toml` exists, pointing at `copy_exclude`.
  - Leave `worktrunk.default-branch` in clones' configs alone.
- **Build and release.**
  - Remove `pkgs.worktrunk` and the hand-built `git-twig` from `flake.nix`
    (`cramEnv`, `devShells`).
  - Remove the `wt` and `git-twig` `--version` lines from `.gitlab-ci.yml`.
  - Update the `cram.toml` comment.
  - Drop `POT_WT`, `wt_bin`, `wt_hint`, `require_wt`, and the twig binary hint
    from [src/exec.rs](../../../../src/exec.rs).
- **Tests.**
  - The harness ([tests/helpers/mod.rs](../../../../tests/helpers/mod.rs))
    creates real repos with real git in a temp root: an origin, a canonical
    clone, and commits on demand, with a fixed git identity and
    `GIT_CONFIG_GLOBAL=/dev/null`. The fake `wt` and its JSON fixtures go.
  - The fake devenv stays.
  - `POT_TWIG` points at a fake for the twig argv tests. One test runs the real
    `pot __twig` path.
  - `tests/e2e.sh` drops `wt` from its tool check and runs once per backend.
  - `tests/bench.sh` drops `POT_WT`.
- **Docs.**
  - README: requirements (git 2.38+, Linux and WSL2 supported, macOS expected
    to work but untested), the backend values, `copy_exclude`, and how merged
    threads clean. Add a WSL2 note: keep the stack inside the Linux filesystem,
    not `/mnt/c`, and expect full copies on ext4.
  - `docs/design.md`: the ownership table, invariants 4, 7, 8, and 9, and the
    subprocess contracts for every git call above.
  - `docs/benchmark.md:167`: the exclude advice now names `copy_exclude`.
  - `CHANGELOG.md` `Unreleased`:
    - Changed: backend default and values, the meaning of Ahead, the doctor
      checks.
    - Added: `copy_exclude`, merged-thread cleaning.
    - Removed: the bundled `wt` and `git-twig` binaries, `POT_WT`.

## Out of scope

- Native Windows, and macOS CI or macOS release artifacts (a separate plan).
- Seeding from the canonical clone instead of a seed thread. This was
  considered and dropped.
- Making twig's resume path copy-on-write (an upstream twig change).
- Cleaning `worktrunk.default-branch` out of existing clones.
- Counting partial merges beyond the first-parent prefix: cherry-picks and
  rebase-merges of later commits still count as Ahead.
- Any change to `pot pull`, which already uses git only.
- Bumping `Cargo.toml` and `cram.toml`; the release commit does that (0.5.0).

## Risks and unknowns

- **A branch checked out in another worktree.** `wt switch` returned the
  existing path, and pot failed on the path mismatch. `git worktree add` refuses
  instead. The check: a test that checks the thread branch out in the canonical
  clone, then runs `pot up`. It must exit 1 naming the other path, with no
  half-created worktree.
- **Path comparison.** git prints the real path, and the stack root may sit
  behind a symlink (the canonical-root comment in
  [src/config.rs](../../../../src/config.rs)). The check: a test whose root is
  reached through a symlink still matches its rows and resumes without
  re-creating.
- **`merge-tree` exit codes.** Exit 1 means conflicts, so the commit is not
  merged. Exit above 1 is an error. The check: a fixture branch that conflicts
  with `ref` reports Ahead = n, and git older than 2.38 (via a fake `git`)
  fails with the doctor hint.
- **Binary search over a non-monotone history.** A ref that reverted squashed
  work can make an older prefix "not merged" while a newer one is. The search
  must never report more than `n` or fewer than the true unmerged tail. The
  check: a revert fixture asserting `0 ≤ Ahead ≤ n` and that `clean` still
  refuses.
- **Squash-merge shapes.** The check: fixtures for the whole branch
  squash-merged (Ahead 0, clean removes it without `--force`), the first two of
  three commits squash-merged (Ahead 1), and nothing merged (Ahead 3).
- **`current_exe()` under cram.** The artifact runs pot from its extracted
  payload. The check: `nix build .#cram` and a `pot up` with the twig backend
  that creates a worktree through `pot __twig`, in the e2e twig run.
- **Modification times.** Linux `FICLONE` writes the copy time. The check: a
  copy test that compares source and destination mtimes for regular files
  (symlinks and directories are exempt).
- **Symlink escape.** The check: a seed with a symlinked directory pointing
  outside the destination; the copy writes nothing beyond the root and warns.
- **`.worktreeinclude` behaviour changes from worktrunk's.** There is no spec,
  and the tools disagree. A pattern such as `**/x.json` no longer finds files
  inside a folder git ignores as a whole (`node_modules/`, `target/`). Users
  must name the folder or a path in it. The check: tests for a plain pattern,
  a folder pattern, a path inside an ignored folder, negation, and no file;
  the README states the rule; the CHANGELOG `Changed` entry names it.
- **The "names a path inside" test.** Deciding whether a line can reach inside
  a folder is pot's own code: the `ignore` crate only answers whether a path
  matches. Lines with a wildcard before the folder boundary (`*/cache/`) must
  not enter every ignored folder. The check: unit tests over the line parser
  for anchored, unanchored, `**`-prefixed, wildcard and negated lines.
- **Walking a large ignored folder.** Entering `node_modules/` to find one
  path inside it walks the whole tree. Because the walk only reaches folders a
  line names, the cost is bounded by what the user asked for. The check: a
  test where an unmatched ignored folder is never read (its permissions set to
  0 so reading it would fail).
- **Detached and missing worktrees in `clean`.** The check: a detached thread
  row removes by path without `branch -D`, and a deleted directory is pruned,
  not refused as a stray.
- **The breaking `ahead` meaning in `--json`.** The check: a CHANGELOG
  `Changed` line naming the field, and a status JSON test pinning the new
  value.
- **Real-git tests need hermetic git.** A user's global config (hooks,
  `init.defaultBranch`, signing) must not leak into tests. The check: the
  suite passes with a hostile `~/.gitconfig` that sets
  `commit.gpgsign=true`.

## Dependencies

None. git-twig 0.6.0 is on crates.io; its dependencies are `anyhow` and `libc`.
The nixpkgs git in the dev shell is newer than 2.38.

## Approach

One MR. Its commits keep the suite green at each step:

1. **Glossary, ADR, plan.** Already written on this branch.
2. **Backend rename.** Add `WorktreeBackend::Git` with `"worktrunk"` as an
   alias that warns. Manifest tests.
3. **Git worktree module and test harness.**
   - New `src/git.rs`: argv builders, porcelain `-z` parsers, and the
     merged/ahead search. These are pure functions over command output, so
     most of the tests are unit tests.
   - Switch the harness to real repos.
   - Port `status`, `up` (create and resume), and `clean` to the module.
   - Delete `wt.rs`, the `WORKTRUNK_CONFIG_PATH` plumbing, and `POT_WT`.
   - Worktrunk is still used for seeding at this point.
4. **Twig crate.** Add the dependency and `pot __twig`, point creation at
   `current_exe()`, and remove the twig binary from the flake.
5. **Seed copy.** New `src/seed.rs` plus the `copy_exclude` manifest key.
   Replace the `copy-ignored` call and delete `seed_branch`. Remove worktrunk
   from the flake, cram, and CI.
6. **Doctor and docs.** The git version check and the leftover-config warning;
   README, design.md, benchmark.md, CHANGELOG.

New dependencies:

- `git-twig =0.6.0`.
- `reflink-copy 0.1`.
- `ignore 0.4` (only `GitignoreBuilder`, for `.worktreeinclude` and
  `copy_exclude`).

Copy parallelism uses `std::thread::scope` with a fixed pool, so pot doesn't
take on rayon.

Rejected (see the ADR): gix, git2, keeping worktrunk for copy only,
reimplementing twig, and calling `git_twig::run` in-process without the hidden
subcommand (twig's output would bypass progress and `--quiet`).

## Acceptance criteria

- `pot up`, `pot status`, `pot clean`, and the seed copy work with no `wt` and
  no `git-twig` on `PATH`, on both backends.
- A manifest with `worktree_backend = "worktrunk"` runs as `"git"` and prints
  one deprecation warning. `"git"`, `"twig"`, and an absent key run without a
  warning.
- `pot up` creates `stack/<thread>` worktrees at `threads/<thread>/<repo>` and
  resumes them on the next run without creating anything. `--dry-run` prints the
  `git worktree add` (or `pot __twig new`) commands and creates nothing.
- `pot status` reports Dirty for any staged, modified, untracked, renamed,
  deleted, or conflicted file and for a submodule with changes, and not for
  ignored files.
- After a squash merge of the whole thread branch into `ref` and `pot pull`,
  `pot status` shows the thread `clean` with Ahead 0, and `pot clean` removes
  it and its branches without `--force`.
- After a squash merge of the first two of three commits, Ahead is 1 and
  `pot clean` refuses without `--force`.
- `pot clean` removes detached worktrees by path and prunes registered
  worktrees whose directory is gone.
- With `copy_ignored_from`, a new thread receives the seed's ignored files.
  `.worktreeinclude`, `copy_exclude`, VCS folders, and nested worktrees are
  honoured. Existing files are kept, symlinks stay symlinks, and regular files
  keep their mtimes.
- A missing or foreign seed folder is a warning, and the thread still starts.
- With the twig backend, new worktrees are created through `pot __twig`, and
  `--quiet` silences its progress.
- `pot doctor` fails on git older than 2.38 with a fix, warns on
  `.pot/worktrunk.toml`, and no longer mentions `wt` or `git-twig`.
- `nix build .#cram` contains `pot` and `devenv` only.
- README, design.md, benchmark.md, and CHANGELOG describe the above, and README
  marks macOS as untested.

## Proof

- `cargo test --locked`, `cargo clippy --all-targets -- -D warnings`, and
  `cargo fmt --check` are clean on Linux.
- `tests/e2e.sh` passes for `worktree_backend = "git"` and `"twig"` with no
  `wt` on `PATH`. It shows a squash-merged thread cleaned without `--force`.
- On btrfs, the seed-copy test reports a non-zero reflinked count, and `du`
  shows no measurable new allocation. Re-run the `docs/benchmark.md` copy table
  and record the numbers.
- `nix build .#cram && ls result/bin` lists only `pot` and `devenv`, and the
  CI build stage passes.

## Open decisions

None. Implementation details not settled here (module names, the thread-pool
size, how warnings are worded) are the developer's call.
