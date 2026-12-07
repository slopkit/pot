---
status: proposed
---
# One thread per thread root; pot is still not a sandbox

Threads used to live side by side under `<root>/threads/<thread>/<repo>` and
`<root>/.pot/threads/<thread>`. Anything opened at the stack root saw every
thread, including an agent that only needed `pot.toml` and `profiles/`, and the
stack files were shared, so a profile change in one task changed every thread.
We now give each thread its own **thread root**: a linked worktree of the stack
repo, whose `repos/<name>` are that thread's worktrees and whose `.pot/` is its
devenv project. The **primary checkout** keeps the canonical clones and may
hold one thread of its own, on the canonical clones themselves. pot finds
threads through `git worktree list` of the stack repo, so it adopts thread roots
it did not create (T3, or a hand-made `git worktree add`). The `threads/` layout
is removed; `pot migrate` moves existing threads.

pot still isolates nothing. A thread root puts one thread in front of an agent;
it does not stop a process from reading a sibling path. Anyone who needs
enforcement runs pot, or the agent, inside a sandbox of their choice.

## Considered Options

- **Keep `threads/` and add `pot enter`, a bubblewrap mount namespace per
  thread.** Prototyped and working, but it makes pot a sandbox, against its
  stated scope, and still left the stack files shared and read-only.
- **A per-thread clone of each repo instead of a worktree.** Would also
  separate refs and objects, but loses the shared object store and reverses
  ADR 0001.
- **One shared branch name across the stack repo and every repo.** Rejected
  for migration: existing thread branches may already be pushed or behind an
  MR. A thread's branch is the one its repo worktrees share; the thread root's
  own branch is independent.

## Consequences

- The stack root must be a git repo for more than one thread. A stack root that
  is not one still runs, with only the primary checkout's thread.
- `pull` can no longer assume a canonical clone sits on its `ref`: when the
  primary checkout holds a thread, the clone is on the thread branch, so the ref
  is fast-forwarded with `fetch origin <ref>:<ref>` instead.
- `[stack].threads_dir` names where `pot new` puts thread roots. It is the one
  manifest path allowed to leave the stack root, because a thread root nested in
  the primary checkout would bring back the problem this decision removes.
- Profiles that derived paths from `.pot/threads/<thread>` must change; repos
  now resolve to `<thread root>/repos/<name>`.
