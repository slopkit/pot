# Upgrade pins: one `pot pull`, then fix what it refuses

A canonical clone stays at the ref it was cloned at until you move it. To pick
up upstream work:

```console
$ pot status                    # every thread, from the stack root
$ pot down chat --thread alice  # stop each thread that uses the repo
$ pot pull chat                 # fetch, fast-forward, replay
$ pot up chat --thread alice    # resume
```

`pot pull` runs in two phases. It fetches each selected repo's `ref` and
fast-forwards the canonical clone to `origin/<ref>`; only after every pin
moved does it rebase each thread worktree whose profile lists a selected repo.
Threads follow the repos, not the profile argument: a thread of another
profile that uses `api` is replayed too. A missing worktree, or a plain
directory where a worktree should be, is a warning and a per-repo skip; run
`pot up` to recreate it. `pull` is git only, so it needs neither `wt` nor a
running devenv.

## Choose the repos

| Form | Selects |
| --- | --- |
| `pot pull` | A numbered checklist on the terminal: `ALL` and every repo start selected, type numbers to toggle, a blank line confirms |
| `pot pull chat` | The profile's repos, in profile order |
| `pot pull chat api` | One repo the profile lists |
| `pot pull --all` | Every manifest repo, in repo-name order |

With no argument and a non-terminal stdin, `pot pull` exits 2; scripts pass a
profile, a profile and repo, or `--all`. EOF on the checklist, or a blank
confirmation after deselecting everything, prints `nothing selected` and exits
0 without touching a ref.

`pot pull --dry-run` prints the clone, checkout, fetch, merge, and rebase
commands and runs only the read-only checks, so it fails where the real run
would.

## What it refuses, and the fix

| Refusal | Fix |
| --- | --- |
| A running thread that uses a selected repo | `pot down <profile> --thread <t>` |
| A thread worktree already mid-rebase | Finish it with `git -C <worktree> rebase --continue`, or `git -C <worktree> rebase --abort` |
| A thread worktree on a detached HEAD | Check out the thread's branch in that worktree |
| A dirty thread worktree in a selected repo | Commit or stash in that worktree, or pull repos the thread does not use |
| A dirty canonical clone | Commit, stash, or discard in `repos/<name>`; keep real work in a thread, because the clone is the pin every thread shares |
| A canonical clone on another branch, or detached | `git -C repos/<name> switch <ref>`, or set the repo's `ref` in `pot.toml` |
| Commits on `<ref>` that are not on `origin/<ref>` | Move them into a thread; pull never resets, pushes, or autostashes |

The running-stack, mid-rebase, detached-HEAD, and dirty-worktree checks run
over every affected thread before a ref moves. The clone checks run per repo
in phase 1: a clone that refuses stops the run, and pins moved for earlier
repos stay moved, so a retry is a no-op for them.

Only selected repos are checked. `pot pull chat api` ignores a dirty `web`
worktree and a dirty `repos/web`.

## After a conflict

Phase 2 stops at the first rebase failure and prints the failing command, the
rebase state, and the worktrees that already replayed. Resolve the conflict
and continue, or abort, so no worktree is mid-rebase, then re-run `pot pull`
to replay the worktrees it did not reach. The pins already moved, so the retry
only fetches and fast-forwards as no-ops before it rebases.
