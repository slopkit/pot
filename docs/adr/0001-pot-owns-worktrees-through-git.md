# pot owns worktrees through the git CLI

pot used to delegate worktree creation, listing, removal and seed copying to worktrunk (`wt`), keeping "no git plumbing" as a design rule. We replace worktrunk with pot's own code that runs the `git` executable, because pot used five worktrunk commands out of a large tool. Worktrunk also chose its own default branch (sometimes over the network) and wrote it into each clone's config, and it needed a private config file and a JSON schema check just to stay predictable. git-twig stays as the copy-on-write backend, but is linked as a crate and run through a hidden pot subcommand instead of being bundled as a separate binary.

## Considered Options

- **gix (gitoxide)**: has worktree add/remove since late 2026, but the API was weeks old, it brings a large dependency tree, and support for filter drivers such as git-lfs was unconfirmed.
- **git2 (libgit2)**: a C dependency in a static musl build, and libgit2 does not run external filters, so LFS repos would check out pointer files.
- **Reimplementing git-twig**: its value is verified copy-on-write (byte checks against the commit, checkout policy, donor choice); a simpler copy would be the riskiest part of the change.

## Consequences

pot requires git 2.38 or newer, for `git merge-tree --write-tree`, which decides whether a thread's work is already merged into the ref. pot now maintains its own seed copy (modification times, symlinks, `.worktreeinclude`), which worktrunk used to maintain.
