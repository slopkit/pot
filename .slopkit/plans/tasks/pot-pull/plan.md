---
title: "pot pull: move selected pins and replay the threads that use them"
status: "status::draft"
kind: task
spec: pot-update
source_mr_iid: 14
split_from_mr_iid: 14
mr_iid: 15
---
# `pot pull` moves the selected pins and replays the threads that use them

**Outcome:** a stack owner runs one `pot pull` command, in picker, profile,
profile-plus-repo, or `--all` form, and every selected canonical clone is
fast-forwarded to `origin/<ref>` and every thread worktree that uses those
repos is rebased onto the new base, with a refusal instead of a lost commit
when a clone or worktree holds local work.
**Spec:** `.slopkit/specs/pot-update/SPEC.md`.

## Problem and evidence

pot never fetches. `grep -rn fetch src/` returns nothing, and the only git call
in the source is `git clone` in [src/clone.rs](../../../src/clone.rs), which
returns early when `.git` already exists. The git binary itself is documented
in [src/exec.rs](../../../src/exec.rs) as "the git executable used only to
create missing canonical clones". So an existing canonical clone is never
touched again after the first `pot up`, and its `main` stays where it was
cloned.

A thread keeps its create-time base for the same reason. `up` resumes an
existing branch with `wt ... switch <branch>` and passes `--base` only on the
`--create` path ([src/argv.rs](../../../src/argv.rs)), so `up --base` cannot
move a thread that already exists.

The cost is visible downstream: `slopkit/chat-stack` ships a hand-written loop
under "Upgrade pins" in `docs/analytics-stack.md` (quoted in the spec), which
hardcodes repo names, runs `reset --hard` on the canonical clones without a
clean check, and rebases thread worktrees with `--autostash`. Every stack that
wants to move forward copies a version of it. The pins are pot's own data, so
this is the one lifecycle step pot does not own.

## In scope

- The four command forms and their usage errors: no argument with a terminal
  opens the picker, `<profile>`, `<profile> <repo>`, and `--all`. A repo
  without a profile, `--all` combined with a profile or repo, and a repo the
  profile does not list are exit 2 before any ref moves.
- The numbered checklist picker: every repo and the `ALL` row start selected,
  one input line toggles numbers, `ALL` selects or clears everything, a blank
  line confirms, invalid input re-prompts, EOF cancels, an empty selection exits
  0 without touching a ref, and a non-terminal stdin exits 2 with a hint.
- Thread discovery from `threads/` and the `.pot/threads/<thread>/profile`
  marker, with a warning and skip for a missing marker, a marker naming an
  unknown profile, a thread whose profile does not list a selected repo, and a
  selected repo missing from a thread that does list it.
- Read-only preflight over every thread touched by a selected repo: a running
  devenv process manager stops the run, a worktree already mid-rebase stops it
  with `--continue`/`--abort` hints, and a dirty worktree in a selected repo
  stops it, while dirty or running state in an unselected repo does not.
- Phase 1 for each selected repo in selection order: ensure the clone, refuse a
  HEAD that is not `<ref>` (except a clone this run created), refuse a dirty
  clone, `fetch origin <ref>`, refuse a local `<ref>` that is ahead of or
  diverged from `origin/<ref>`, then `merge --ff-only origin/<ref>`. Every pin
  moves before any thread is replayed.
- Phase 2: `rebase <ref>` against the local fast-forwarded ref in each
  qualifying worktree, stopping at the first conflict with thread, repo, path,
  continue/abort hints, and a report of what already replayed.
- Reporting: one phase line per repo and per thread/repo, a pin and thread
  summary, `no threads to replay` when nothing qualifies, `nothing selected` for
  an empty or cancelled picker, and no success summary on failure or dry run.
- A guard on `<ref>` before it reaches git's argv, because the manifest is the
  one input this command passes to a new set of subcommands.
- The running-stack check lifted out of `clean` into one shared helper
  parameterised by the action word, so `pull` says "before pulling" and `clean`
  keeps its current wording, hint, and skip rules.
- The git executable's description and the `pot doctor` git hint stop saying
  git is only for cloning, because `pull` gives it a second and third job.
- The fake git used by the test harness gains the environment knobs the fake
  worktrunk already has, for HEAD ref, porcelain status, local commit count,
  rebase-in-progress path, and per-subcommand exit status.
- Tests at the existing subprocess seam that assert exact argv and order, the
  end-to-end additions to `tests/e2e.sh` against local origins, and the docs:
  README command row and picker mention, `docs/design.md` CLI block, behaviour
  bullet, subprocess contracts, and the extended canonical-clone invariant, and
  a `CHANGELOG.md` `Unreleased` → `Added` entry.

## Out of scope

- An arrow-key TUI picker, autostash, auto-commit, or auto-abort of dirty work.
- Running `pot down` or starting devenv; the sequence stays `pot down`, `pot
  pull`, `pot up`.
- Creating or removing worktrees, changing a thread's repo set, or merging a
  thread back.
- Pushing anything, submodules, LFS, multi-remote support, a `--base` override,
  remembering a create-time base, or fetching a branch other than `<ref>`.
- Pulling a repo outside the manifest or outside the named profile.
- Any manifest, config, or state-file change; `pot.toml` stays as it is.
- Bumping `Cargo.toml` or `cram.toml`; the release commit does that.
- Guarding the `--branch` and `--base` flags that `up` already passes to
  worktrunk. That argv predates this task and a fix there is its own change.

## Risks and unknowns

- **Partial phase 1 must not replay anything.** A failure on the second repo's
  fetch after the first repo's fast-forward has to leave every worktree alone.
  The check is a fake-git run whose second fetch fails: the argv log contains no
  `rebase` at all, and the first pin stays moved.
- **`rev-parse --git-path rebase-merge` always prints a path.** Only the
  directory's existence says a rebase is in progress, so a check that trusts the
  command's exit status would refuse every clean worktree. The check is a
  worktree with neither directory present still passing preflight.
- **`merge --ff-only` says "Already up to date" for an ahead-only ref.** The
  `rev-list --count origin/<ref>..<ref>` refusal has to run first, or a clone
  with local commits slips through. The check is an ahead-only fixture: the run
  stops with the commit count and never reaches `merge`.
- **A failed rebase is not always a conflict.** A hook or a missing identity can
  fail the rebase without leaving `rebase-merge` behind. The failure report has
  to re-check the two paths after the call and say "not mid-rebase, inspect the
  worktree" rather than assume. The check is a fake `rebase` that exits 1 and
  creates neither directory.
- **Extracting the running-stack check can change `clean`.** Reusing the helper
  must keep `clean`'s current message, its `--thread` hint, and its
  skip-when-devenv-missing behaviour; `tests/clean.rs` asserts the hint string
  today. The check is those cases passing unchanged.
- **A dry run that runs one mutating command is worse than no dry run.** The
  check is an argv log from `--dry-run` with no `clone`, `checkout`, `fetch`,
  `merge`, or `rebase` line, on both the clean and the dirty path.
- **The end-to-end script already leaves `threads/e2e/a` dirty.** It edits
  `devenv.nix` with `sed` and does not commit, so a pull inserted naively
  before `pot clean` would be refused by its own preflight. The check is the e2e
  run itself: it commits that edit on `stack/e2e` first, and the commit then
  doubles as proof that the replay keeps thread work.
- **`--all` cannot preserve `pot.toml` order.** `Manifest.repos` is a
  `BTreeMap`, so repo order is already alphabetical by the time any command sees
  it. A test that expects file order fails no matter how `pull` iterates. The
  check is an `--all` run over a manifest whose file order is not alphabetical,
  asserting the sorted order that `pot ls` reports.
- **A manifest `ref` is untrusted text reaching git's argv.** `ref` is only
  checked for non-empty. A value starting with `-` is read as a git option, so
  `ref = "--upload-pack=..."` turns `git fetch` and `git checkout` into
  arbitrary command execution as the user running `pot`. The check is a
  manifest with a leading-dash ref: the command exits 2 naming the repo, and the
  argv log holds no git call.
- **Picker behaviour under a pipe.** Enter-to-confirm and EOF are stdin states,
  not terminal features. The check is the pure toggle function plus a piped
  invocation that exits 2 with the hint rather than hanging.

## Dependencies

None. The task starts immediately. It extends `tests/e2e.sh` after the existing
`pot down` block and before `pot clean`, and that block has to gain one commit
before the pull assertions.

## Approach

A new `pull` module sits beside `up` and `clean`, following the rule the repo
already uses for `plan.rs`: selection, thread discovery from markers, phase
order, and picker toggling are pure functions over the manifest, the repo list,
and input lines, so tests never need a terminal or a real repository. The
subprocess work is a thin loop over those plans through the existing `Runner`
seam, with `Progress::phase` for the `[i/n]` lines. The new `fetch`,
`merge --ff-only`, `rebase`, `checkout`, and read-only `rev-parse`,
`status --porcelain`, `rev-list --count`, and `rev-parse --git-path` argv
builders live in `argv.rs` beside the switch, list, and remove builders, so the
integration tests keep asserting exact commands. Clap carries the four forms and
the conflicts. The running-stack check moves from `clean.rs` into a shared
helper that takes the action word, rather than being copied, because two copies
would drift on the devenv-not-installed and no-marker cases.

Reuse rather than reimplement where the seam already exists:

- Thread discovery is `thread::names(m, None)`, which already sorts the
  directories under `threads/`; `pull` filters the names through
  `is_plain_name` so a dot-directory is not reported as a thread with a missing
  marker.
- The clone step is `clone::ensure_repo`, whose return value already says
  whether this run created the checkout. That boolean is exactly the one
  exception in the HEAD check, so `pull` does not grow a second existence check.
- The dry-run command list goes to stdout, like `clean` and `clone` do; progress
  and warnings stay on stderr, so the printed commands can be piped.

Decisions taken while planning, with the evidence that settles them:

- **`--all` runs in repo-name order.** `Manifest.repos` is a `BTreeMap`
  ([src/config.rs](../../../src/config.rs)), so the loader has already sorted
  repos before `pull` sees them. Profile order is a `Vec` and is preserved for
  the `<profile>` form. Making `--all` follow file order would mean an
  order-preserving map across every command, which is a different task. The
  README and `docs/design.md` say `<profile>` uses profile order and `--all`
  uses repo-name order.
- **The stop hint names the thread, not only the profile.**
  `clean::ensure_not_running` already says `pot down <profile> --thread
  <thread>`, and `tests/clean.rs` asserts that string. The spec's shorter
  `pot down <profile>` is shorthand, and it is wrong for a thread that is not
  named after its profile, so both commands keep the longer form.
- **"Repo not listed by the profile" is a new `ConfigError` variant.** Only
  `ConfigError` maps to exit 2 (`is_usage_error` in
  [src/config.rs](../../../src/config.rs) is a downcast), so a bare
  `anyhow::bail` would exit 1 and fail the acceptance criterion. The variant
  carries the profile, the repo, and the profile's repos, and its hint tells the
  user to pick one of them. Clap covers the flag and positional conflicts at
  exit 2 without hand-written validation.
- **A missing worktree skips that repo in that thread, not the whole thread.**
  The spec's phase 2 step and its edge-case table both say per repo; only one
  preflight sentence says per thread. Per-repo is also the kinder failure: the
  thread's other repos still move, and `pot up` fills the gap from the new base
  on the next run. The warning names the repo and the thread once.
- **A clone created by this run is switched with a plain `git checkout <ref>`.**
  A full clone already has `origin/<ref>`, and checkout's DWIM creates the
  tracking branch when the local branch is absent or switches to it when it
  exists. It is the only checkout `pull` ever runs, so it gets its own argv
  builder and a dry run prints it instead of running it.
- **`ref` is validated before git sees it.** Reject an empty ref, a leading
  `-`, and any whitespace or control character with exit 2 and the repo name.
  Git itself forbids all three in a ref name, so the guard loses no legitimate
  value, and it turns a command-injection vector into a usage error. The argv is
  otherwise exactly the spec's shape; no `--` is inserted, because the guard is
  what makes the arguments safe.

Rejected: `reset --hard origin/<ref>`, which is what the copied loop does and
which loses local work; `--autostash`, which hides the user's files from `pot
status`; `git fetch origin <ref>:<ref>`, which git refuses for a checked-out
branch; and the earlier thread-scoped `pot update <profile> --thread` shape,
which leaves sibling threads on an old base.

## Acceptance criteria

- `pot pull chat` moves the `chat` profile's canonical refs to their origins in
  profile order and replays the `chat` threads onto them; a second run reports
  the pins as already current, rebases as a no-op, and exits 0.
- `pot pull chat ui` moves and replays `ui` only, including in threads of other
  profiles that list `ui`; a thread that does not list `ui` is untouched.
- `pot pull --all` covers every manifest repo in repo-name order, which is the
  same order `pot ls` prints.
- `pot pull` on a terminal offers the numbered checklist; Enter with all rows
  selected pulls the whole stack, toggling numbers selects a subset, and the
  `ALL` row stays consistent with the repo rows after each input line.
- A picker confirmed empty, or ended by EOF, prints `nothing selected`, exits 0,
  and leaves every ref where it was.
- `pot pull` with piped stdin and no arguments exits 2 with a hint to pass a
  profile, a profile and repo, or `--all`.
- `--all` with a profile, a repo without a profile, and a repo the profile does
  not list each exit 2 before any ref moves, and the last one names the repo and
  the profile's repos.
- A dirty worktree in a selected repo stops the run before any pin moves and
  names every dirty selected repo in that thread; a dirty worktree in an
  unselected repo does not block the pull.
- A thread whose stack is still running stops the run with a hint naming
  `pot down`, the profile, and the thread.
- A worktree already mid-rebase stops the run with `rebase --continue` and
  `--abort` hints naming the path.
- A canonical clone whose HEAD is not `<ref>` stops the run naming the repo,
  except a clone created by this run, which checks out `<ref>` from
  `origin/<ref>` first.
- A canonical `<ref>` that is ahead of or diverged from `origin/<ref>` stops the
  run with the repo and commit count, and never runs `merge --ff-only`.
- A repo whose fetch or fast-forward fails after an earlier repo moved leaves
  the earlier pin moved, replays no thread, and says which pin already moved.
- A rebase conflict stops at the first one, names thread, repo, and worktree
  path with continue/abort hints, reports what already replayed, and does not
  replay later threads.
- A rebase that fails without leaving a rebase in progress is reported as not
  mid-rebase, with the worktree path to inspect.
- A thread with no profile marker, or one whose marker names a profile that is
  no longer in the manifest, is skipped with a warning while the rest of the
  pull proceeds.
- A selected repo missing from a thread whose profile lists it produces one
  warning naming repo and thread, no rebase for that repo there, and the
  thread's other selected repos still replay.
- A manifest `ref` that is empty, starts with `-`, or contains whitespace is
  refused at exit 2 with the repo named, before any git call runs.
- `pot pull` completes with no worktrunk installed, since it uses git for every
  ref move.
- `--dry-run` with any form prints the commands it would run on stdout, runs no
  mutating git command, and still fails on the dirty, running, or mid-rebase
  state the real run would refuse.
- `pot clean` keeps its current behaviour, messages, and hints.
- README, `docs/design.md`, and `CHANGELOG.md` document `pull`, its forms, the
  picker, and the new git subprocess calls, and the design text says pot never
  rewrites a canonical clone that has local work.

## Proof

- `cargo test` passes, including the new pull cases that assert exact argv and
  order for selection, phase 1, preflight refusals, phase 2, the picker, and
  the exit codes, plus the unchanged `tests/clean.rs` cases.
- `cargo clippy --all-targets -- -D warnings` and `cargo fmt --check` are clean.
- The pull test module shows, in its argv logs: the `--all` order against a
  manifest whose file order differs from alphabetical; a failed second fetch
  with no `rebase` anywhere in the log and the first repo's `merge --ff-only`
  present; an ahead-only clone with the `rev-list --count` result in the error
  and no `merge`; a `--dry-run` log with only read-only git subcommands; and a
  run with `POT_WT` pointing at a path that does not exist.
- `tests/e2e.sh` passes against local origins and shows, in its output: the
  thread's `sed` edit committed on `stack/e2e` before pulling, two canonical
  refs equal to their origins and a thread branch containing both the upstream
  and the thread commit after `pot pull chat`; only repo `a` moved after `pot
  pull chat a`; a conflict that leaves the worktree mid-rebase and is restored
  by `git rebase --abort`; a dirty `a` worktree that leaves the canonical `a`
  ref untouched while a dirty `b` worktree does not block `pot pull chat a`; and
  a dry run whose printed commands match no ref movement.
- A run on a real stack (`pot down`, `pot pull`, `pot up`) shows the thread back
  at zero commits behind in `pot status`, and a dirty thread refusing the pull.
- The README command table renders a `pull` row, `docs/design.md` lists the
  four forms and the fetch, merge, and rebase contracts, and the changelog entry
  is under `Unreleased` → `Added`.

## Open decisions

None. The spec settles the command forms, the picker, the refusals, and the
reporting; the points it leaves loose are settled above with the code that
answered them, and anything else is the developer's call while implementing.
