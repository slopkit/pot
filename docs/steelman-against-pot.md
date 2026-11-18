# The steelman against pot

This is the strongest case that pot should not exist in its current form. It is written as an argument, not a balance sheet, because the balance sheet is in [comparison.md](comparison.md). Read this as the opposing brief: if these points do not land, pot is probably right.

## The premise is doing too much work

pot assumes a population that needs N repos *running together, locally, per task*. That population is smaller than the argument implies.

The repos that must change atomically should be one repo. The repos that do not change atomically talk over HTTP, a queue, or a published package, and you only need the one you are editing plus a deployed or shared dependency. "Several repositories that only work together" is a description of a coupling problem, and a monorepo is the direct fix. pot makes the coupling comfortable instead of resolving it, and comfortable coupling is coupling you keep forever. Every day you keep it, you pay the cost pot does not remove: N MRs, N CI pipelines, N version pins, N review cycles, and one more tool that must stay working.

That leaves the real market: teams that cannot merge their repos for ownership or permission reasons, run Nix, run devenv 2.4+, run worktrunk, work on one Unix machine, and want several full stacks resident at once. That is not a market segment. That is one person's excellent setup, generalized. `omega`, `discworld`, SOPS, devenv, worktrunk, GitLab with a `nix` runner tag. pot is a very good personal tool that is being written up as a category.

## The economics lose to a script

pot's core loop is: create or resume a branch and worktree per repo, write a project directory, exec devenv with `-o` overrides. Repo set, refs, and profiles are a TOML file. That is a shell function and 40 lines of Python, or a `justfile` with a `for` loop. The script has no toolchain of its own, no version constraints, no Nix evaluation of pot itself, no lockfile for pot, and no manifest schema to migrate. A new hire reads it in two minutes and can change it.

Against that, pot offers validation, `doctor`, `status --json`, and refusal semantics. Those are real. They are also the parts a script accumulates in a week, and they are the parts that are hardest to justify *before* you have felt the pain. The comparison document lists "a `bootstrap.sh` and a wiki page" as the baseline and then dismisses it in four bullets. The honest accounting is that most teams are better served by the script, and the ones who are not already know who they are.

## pot owns none of its own critical path

pot writes no git plumbing and evaluates no Nix. That is presented as discipline. It is also a structural weakness: every failure a user cares about happens inside a tool pot does not control.

- worktrunk is roughly a year old, ships constantly, and its JSON is not a contract pot can enforce. `wt switch` output shape already changed once in pot's own changelog ("reads the current top-level `path` field and keeps the old nested shape as a fallback").
- devenv's `--from` is new enough that pot's doctor refuses anything below 2.4. pot's central mechanism depends on a very recent flag of a fast-moving tool.
- The worktree path template, the branch listing, the removal flags, the process manager socket, the port allocation, the lockfile format: all owned elsewhere.

So when pot breaks, pot can only report the breakage. It cannot fix it without either reimplementing the layer it refused to own or waiting upstream. "Small and testable" is the same sentence as "thin and replaceable."

## It will be absorbed

The value pot adds is one flag assembly and one directory convention. That is the easiest kind of feature for an incumbent to swallow.

- worktrunk already has `hash_port`, copy-on-write build caches, hooks, and per-branch state. A `[[repos]]` section and a `--stack` flag is a smaller step for worktrunk than pot's entire existence.
- devenv already accepts `--from` and `-o`. Multi-root projects, or a first-class notion of "this project has N checkouts," is the obvious next feature, and it would be strictly better placed inside devenv than outside it.
- Nx, Turborepo, or a meta-repo tool can add a "polyrepo workspace" mode without leaving their own product.

Any one of those ends pot overnight, and none of them requires as much work as pot took. The defensible artifact in this space is not a CLI. It is a manifest format, or a plugin that lives inside the worktree tool, or nothing.

## The state model is the weak point

"No state file, derive everything" is sold as an invariant. It is also a refusal to know intent.

pot can see which directories exist and what `wt list` says. It cannot see what a thread was supposed to be. A worktree deleted by hand, a branch created outside pot, a profile edited after `up`, a `.pot/threads` directory left from a failed run, a thread whose profile no longer exists: all of these become "whatever is on disk." `status` reports what is there, not what should be there. Compare a compose file or a Kubernetes manifest: declared desired state, reconciled, drift reported. pot is an imperative sequence with a derived read, and the read cannot distinguish "clean" from "partially destroyed."

The consequence shows up in cleanup. Because pot cannot prove a thread is finished, it refuses on dirty worktrees and unmerged commits. That is the right default and the wrong ergonomics: the ordinary end of a task is a squash-merge, which leaves commits not on the default branch, so the ordinary path hits the refusal and the user learns `--force`. Once `--force` is muscle memory, the safety is decoration.

## One machine cannot host the thing being promised

Each thread is a full devenv project: its own `.devenv`, its own `devenv.lock`, its own process manager, its own services, its own port allocation. "Two tasks can run at the same time" is true in the scheduler sense and false in the resource sense.

Five worktrees means five dev servers. The published numbers for a single Next.js dev server are 500 MB to 2 GB. Add Postgres, Redis, a worker, and a language server per thread, and a 16 GB laptop with an editor and a browser supports one thread, maybe two. That is the same as no isolation, with more moving parts. pot does not report resource pressure and cannot cap it.

Per-thread `devenv.lock` compounds this: the lockfiles can diverge per task, so "reproducible" becomes "reproducible per thread," and `pot ci` verifies a lock nobody is necessarily developing against.

## Ports are not actually isolated

devenv allocates a free port by probing at evaluation time, then releases it before the process binds. That covers ports declared in the profile, and only those.

Everything else on the host is shared across every thread: a Postgres on 5432, a Redis, an S3 mock, a license server, a mobile emulator, `/etc/hosts`, a browser profile with cookies and `localStorage`, a local DNS entry, a Docker daemon, a fixed port hardcoded in code. The invariant "threads do not share ports" is a statement about a self-contained profile. Most real stacks are not self-contained, and the ones that are have usually already containerized the offending dependency.

## The bottleneck is elsewhere

The comparison document's own cited numbers point away from the pitch: a quarter of agent PR pairs conflict textually, and a large share of two-agent pairs do. Agent throughput is limited by review capacity, integration, and trust, not by how fast a checkout appears. pot removes seconds from a task that takes tens of minutes, and does nothing about the parts that actually gate throughput. A ten-second `pot up` against a forty-minute agent run is a rounding error. The tool is optimizing the cheapest step.

## The safety is aimed at the wrong actor

pot refuses dirty worktrees, unmerged commits, and a running stack. That protects a careful human from a slip. It does not protect anything from an agent, which runs the same binary with the same UID, can pass `--force`, can `rm -rf threads/`, can `git branch -D`, and shares your home directory, SSH keys, cloud credentials, and Docker daemon. The guardrails are calibrated to the actor who was never the risk. The actor who is the risk needs a kernel boundary, which the document correctly concedes pot does not provide.

## The evidence is a document, not a measurement

The strongest objection to [comparison.md](comparison.md) is methodological. It was written by pot's author, compares at the level of vendor claims, and its "issues pot solves" section contains no measured outcome. There is no benchmark for the central claim. Nobody has shown, on one three-repo stack:

- time to a green composed stack for pot vs a `justfile` vs Compose vs a devcontainer
- agent task success rate, or review-bounce rate, with a composed runtime vs per-repo loops
- a single case where the composed local runtime caught something the per-repo loop and CI would have missed
- the resource ceiling: how many threads before the machine swaps, and what that does to task latency

Until those exist, the comparison is an architecture essay, and the steelman's answer to an architecture essay is: "plausible, unproven, and the burden is on the tool."

## Second-system risk, with a track record

The four original pain points are real and have been attacked for a decade by meta-repo tools, worktree tools, and every CDE vendor. The usual failure mode of a thin orchestrator is that it rots when its dependencies move, or it grows until it becomes what it replaced. pot's own changelog shows the second path already: 0.1 to 0.2 added per-thread projects, `doctor`, progress reporting, JSON output, and stricter validation. The stated non-goals are forge operations, multi-machine state, and a daemon. The pull toward agent orchestration, review, and remote execution is stronger than the non-goal list, and pot has no funding to follow it.

## Where pot is worse than doing nothing

- Single repo. You now need a `pot.toml`, a profile directory, and pot on the PATH to do what `wt switch -c` plus `devenv up` already did.
- Debugging. When something fails you must learn pot's argv *and* devenv's model, and pot's error is a subprocess tail.
- `pot ci` is a second CI entry point that someone must keep green, duplicating what the repos' pipelines already assert.
- Threads accumulate, silently, on the machine you were trying to keep clean.

## The objections that survive contact

Most of the above can be answered. Three cannot be answered by argument, only by evidence:

1. **Absorption.** If worktrunk or devenv ships this, pot is gone. Nothing in pot's design prevents that, and pot's architecture invites it.
2. **The resource ceiling.** If a developer can only run one full thread, per-thread isolation is a feature that exists on paper.
3. **Measurement.** If a script and a per-repo loop reach the same outcome in the same time, pot is a preference, not a tool.

## What the first benchmark run changed

`tests/bench.sh` now exists, and one run on `stack-agency` already moves three of these objections. Results are in [benchmark.md](benchmark.md).

- **The economics got worse for pot, not better.** pot's own work is 252 ms per thread for three repos. Plain `git worktree add` is 80 ms. The orchestration overhead is ~170 ms, which is real but is not the difference between a good and a bad day. A script that skips pot's validation, `status`, and cleanup is cheaper, and this is the number that says so.
- **The resource ceiling is now measured, and seeding moves half of it.** One thread of the demo stack is 11.18 GB, of which 10.0 GiB is per-worktree cargo targets and 373 MiB is per-worktree `node_modules`. Without a seed, two threads need roughly 25 GB free. With `copy_ignored_from`, the same two threads need about 25 MB of new data, because the copy is reflinked. The ceiling is now the compile, not the disk.
- **The measurement objection is only half answered.** Setup, clone, clean, and per-thread disk now have numbers and a reproducible method. `up`, `resume`, and residency do not: the full run did not fit on this host. No time-to-green comparison against Compose and no catch-rate for the composed runtime exists yet, so the central claim is still unproven.
- **The disk half of the sharing claim is now supportable, with a caveat.** `[profiles.*] copy_ignored_from` seeds a thread from a warm one with `wt step copy-ignored`. Measured: 14.6 GB of build output and dependencies arrive in 0.8 s at no measured disk cost on btrfs. But Cargo keys artifacts by package path, so the workspace crates still rebuild; the copy saves disk and `npm install`, not compile time. The blog post can claim installation and disk sharing, not build-time sharing.

## What would still refute this steelman

- A time-to-green benchmark on one real three-repo stack, against the script and Compose, with cold and warm numbers.
- Evidence that two or more full threads are routinely resident on a 16-32 GB machine without degrading the task, or a story for capping them.
- A case where the composed local runtime caught an integration failure that per-repo loops plus CI missed, written down at the time it happened.
- A path for a team that is not already Nix-maximalist, or an explicit statement that this is a personal tool and the market is people who look like the author.
- A moat that is not "we got there first": a manifest format others adopt, or a plugin position inside worktrunk or devenv.

If none of those arrive, the correct reading is not "pot is wrong." It is "pot is a well-built local tool for a narrow, real workflow, and the comparison document is advocacy rather than evidence."
