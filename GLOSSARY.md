# pot

pot runs a stack of repositories as one development environment, with an isolated branch and checkout per task.

## Language

### The stack

**Stack**:
A set of repositories that only work together, described by one manifest at the stack root.
_Avoid_: Workspace, monorepo

**Repo**:
One repository named in the manifest, with a remote URL and a ref.
_Avoid_: Project, module

**Ref**:
The branch of a repo that new threads start from and that their work is measured against.
_Avoid_: Default branch, main, base (when meaning the manifest value)

**Canonical clone**:
The single local clone of a repo, kept in the primary checkout, that every thread's worktree of that repo is created from; only `pull` moves its ref.
_Avoid_: Main checkout, source repo

**Primary checkout**:
The stack root that holds the canonical clones; it may also hold one thread, worked on in the canonical clones themselves.
_Avoid_: Main worktree, canonical thread

**Profile**:
A named subset of the stack's repos together with the environment definition that runs them.
_Avoid_: Environment, config

### Threads

**Thread**:
One task: one branch in every repo of a profile, one worktree per repo, and its own running environment, all inside one thread root. When the work is a Pile Thread, pot's thread is the local checkout of it.
_Avoid_: Workspace, session, task branch

**Thread root**:
A checkout of the stack that holds exactly one thread: a worktree of the stack repo, or the primary checkout. Its name is the thread's name.
_Avoid_: Thread directory, thread worktree

**Thread branch**:
The branch a thread has checked out in every one of its repos; it identifies the thread inside each repo. The thread root's own branch may differ.

**Pile Thread**:
A Thread on a Pile server: the conversation, review and Checks of one piece of work. A thread belongs to one when its thread branch has the name Pile gave to the Pile Thread. Say "Pile Thread" in full, because "thread" alone is pot's own.
_Avoid_: Remote thread, upstream thread, merge request

**Seed thread**:
A long-lived thread whose ignored files (dependencies, caches, local settings) are copied into new threads of a profile so they start warm.
_Avoid_: Cache thread, template

**Worktree backend**:
The method pot uses to create a thread's worktrees: plain git, or copy-on-write from a nearby checkout.
_Avoid_: Worktree tool

### Thread state

**Dirty**:
A worktree with staged, modified, untracked, renamed, deleted or conflicted files, or a submodule with changes; ignored files never make it dirty.

**Merged**:
A thread branch whose work is already on the repo's ref: merging it into the ref would change nothing, as after a squash merge.
_Avoid_: Integrated, landed

**Landing**:
What Pile does to bring a Pile Thread's branches into the main branches. pot shows its state and never starts it. Merged is pot's own finding from git and needs no server.
_Avoid_: Merge

**Ahead**:
The number of thread-branch commits whose work is not yet on the repo's ref in its canonical clone: the commits after the newest one that is already merged. Zero when the whole branch is merged.
_Avoid_: Unmerged, unpushed
