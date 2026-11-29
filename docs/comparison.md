# pot against other development-environment setups

Two questions decide how a task is isolated:

| | Source isolation | Runtime isolation |
|---|---|---|
| Question | Where does this task's code live? | Which ports, services, caches, and process manager does it use? |
| Usual answer | branch, worktree, clone, container filesystem, VM disk | devenv project, compose project, namespace, VM |

Most setups answer one question well and leave the other to the developer. A monorepo shares source and shares the runtime. Docker Compose isolates the runtime and shares the source. A microVM answers both by buying a whole machine per task, and the bill arrives as cold start, RAM, and setup work.

`pot` answers both for a stack of repositories: one manifest names the repos and the profile, one thread id gives a branch in every repo and a worktree per repo, and one devenv project per thread gives that thread its own process manager, ports, and `.devenv` state.

## Monorepo

Nx, Turborepo, Bazel, Pants, Buck2, moon, Rush, Lerna, Cargo workspaces, Gradle composite builds.

The monorepo is the strongest answer to *source* coupling. One commit updates a library and every consumer, one CI pipeline validates the result, one version policy holds, and a refactor is a single review instead of a release train. [Nx's own comparison](https://nx.dev/docs/kb/monorepo-vs-polyrepo) puts it plainly: monorepos optimise for atomic changes and shared tooling, polyrepos optimise for team isolation.

Good:

- Atomic cross-cutting change, validated together.
- Shared build graph, affected-only CI, remote cache.
- One toolchain, one lockfile, one set of conventions.
- Easy code sharing without publishing packages.

Bad:

- CI cost grows linearly with package count unless the build graph does the work. [Vercel's framing](https://vercel.com/i/monorepos-full-stack-teams): a monorepo without incremental builds and a shared cache is *worse* than a polyrepo, not equivalent.
- Polyglot stacks break the story. Turborepo covers JS/TS; Bazel covers everything at the cost of weeks of platform work.
- Repository-wide permissions. Everyone sees all code.
- It is a one-way door: splitting later costs more than merging did.
- It does not fix what ails a task. Two agents in one monorepo still share one checkout, one set of ports, one database, one dev server, one `node_modules`.

Against pot, a monorepo does not give you:

- A task boundary. Branches and worktrees are still your job, and `node_modules` is still per-worktree ([pnpm documents this](https://pnpm.io/git-worktrees) and ships a global virtual store because of it).
- A per-task runtime. Two worktrees still bind the same port, share the Docker daemon, and share one database name.
- Adoption when repos are separately owned, separately deployed, or separately permissioned. That is the case pot exists for.

pot is not a monorepo replacement, and it does not pretend to be. It gives polyrepo a coordinate system. If your repos *should* be one repo, merge them; pot makes the merged repo unnecessary, not the other way round.

## Polyrepo with a meta-repo

Android's `repo`, ROS's [vcstool](https://github.com/dirk-thomas/vcstool), [meta](https://github.com/mateodelnorte/meta), [git-nest](https://github.com/f-steff/git-nest), [repoweave](https://github.com/cwalv/repoweave), and plain `git submodule` / `git subtree`.

A manifest lists repos, a command clones them all, and you work in one tree. This is the closest ancestor of pot's manifest, and the closest competitor is repoweave: manifest plus lock, workweaves that extend `git worktree` across N repos, per-workweave `node_modules` and `target`, plus transactional landing and `abort`.

Good:

- One clone command, reproducible workspace.
- Repos keep their own history, CI, ownership, and permissions.
- Language-agnostic by construction.
- Cheap exit: the subprojects stay ordinary git clones.

Bad:

- The manifest is the single point of truth and it goes stale silently. Nothing breaks when a pin drifts, so nothing fixes it.
- One checkout is not one commit. A cross-repo change is still two merges ([meta-repo design rules](https://layra4.dev/architectures/repository-strategy/meta-repo)).
- Submodules specifically: detached HEAD, nested `.git` state, no batch operations, silent overwrites.
- `repo sync` leaves detached heads; you follow with `repo forall -c "git checkout main"`.
- Almost none of these tools compose a *runtime*. They give you a tree, then stop. repoweave is explicit that toolchain pins are left to `.mise.toml`, `.envrc`, or `devcontainer.json`.

Against pot, a meta-repo does not give you:

- A branch identity per task. Each repo gets whatever branch you happen to check out.
- Per-task ports, process manager, or service state.
- A verified precondition set. pot is declarative *and* checked: unknown keys fail, unknown repos fail, `doctor` names the fixing command.

pot's manifest is deliberately narrower than a general meta-repo: repos, refs, clones, profiles. It does not try to be a package manager or a task runner.

## docker compose (and devcontainers)

Compose, Compose Watch, devcontainer.json, Docker Desktop, OrbStack, Colima.

Compose is the default way to say "these services, these ports, these volumes." For a dev loop it brings Postgres, Redis, Mailhog, and a second service up in one command, on every OS, with the same result.

Good:

- Ubiquitous and declarative. Every developer already has it.
- Real service versions, healthchecks, dependencies, networks.
- Language-agnostic, no Nix, no build system.
- Compose Watch adds `sync`, `rebuild`, `sync+restart`, and `sync+exec`, which removes most bind-mount pain.
- devcontainer.json is a portable standard shared by VS Code, Codespaces, and DevPod.

Bad:

- Compose isolates *services*, not *tasks*. It has no concept of a branch, a worktree, or a repo set. The source you edit is still the host checkout.
- Ports are not isolated. `docker compose -p` renames the project; it does not move a single host port. Compose prefixes volumes and networks with the directory name and leaves `5433:5432` alone. [This is a known failure mode for agent worktrees](https://umar.codes/docker-port-isolation), and it has already produced a tool ([wtc](https://www.worktree-compose.com/)) that exists only to invent ports and rewrite `.env` per worktree.
- The host toolchain still matters for the fast path. Bind mounts on macOS cross a VM boundary; installs run 3-4x slower than into a named volume, and file events arrive seconds late.
- State accumulates: dangling volumes, orphan networks, containers for directories that no longer exist. `down` does not remove volumes; `down -v` removes more than you meant.
- Two sources of truth for the environment: the compose file and the CI image. They drift, and `compose.override.yaml` drift is invisible.

Against pot, Compose does not give you:

- A task unit. pot's unit is a thread; compose's is a project directory.
- Ports and processes per task without per-task `.env` surgery.
- Any git work at all. pot creates the worktree, the branch, and the project directory in one command.
- Cleanup that refuses to delete unmerged work.

pot does not replace the services. The profile's `devenv.nix` can still run compose, or native devenv services with readiness probes and `ports.<name>.allocate`, which is the more useful primitive here: devenv allocates a free port per project, so two threads do not fight.

## MicroVMs and sandboxes

Firecracker, Cloud Hypervisor, Kata, gVisor, E2B, microsandbox, Docker Sandboxes, Lima, Colima, OrbStack, Tart, mvm.

A VM boundary per task. The strongest isolation available locally, and the only defensible answer when the code is untrusted.

Good:

- Hardware isolation. A kernel bug is not an escape.
- E2B and Firecracker boot in well under a second; [E2B advertises sub-100ms](https://amux.io/guides/ai-agent-sandboxing/).
- Snapshot and restore, so a warm image can be resumed cheaply.
- Docker Sandboxes gives a local agent its own microVM *and* its own Docker daemon, which removes the shared-daemon problem entirely.
- You can hand an agent root and a network without flinching.

Bad:

- The VM is not your stack. A fresh microVM has a kernel, not your repos, your Nix store, your database, and your seed data. Building that per task is the expensive part, and it is not what microVM READMEs measure.
- Per-task cost is real: RAM per VM, disk per image, and a rebuild whenever the stack definition changes.
- Host integration is the tax: file sync, port forwarding, IDE attach, clipboard, credentials, and the difference between "works in the VM" and "works on my machine."
- Debugging crosses a boundary. Strace, a profiler, and a debugger all need a story.
- Snapshots capture a filesystem, not a git task. Branch identity, worktree layout, and cleanup are still yours.
- [Daytona is containers (Sysbox) by default](https://docs.microagent.sh/getting-started/choosing-microagent/); VM and Kata sandbox classes are opt-in. "MicroVM" in marketing is not always microVM in the process table.

Against pot, a microVM does not give you:

- The stack. pot's value is that the composed environment boots at all; a VM gives you a place to build that by hand.
- A thread identity that maps to branches in several repos.
- Cheap idle. A stopped thread costs disk; a stopped VM costs an image and a rebuild.

This is the honest boundary: **pot is not a sandbox.** Threads share your UID, your home directory, your SSH keys, and your Docker daemon. If the agent is untrusted, run pot's thread inside a sandbox or a VM. The two compose: a microVM is a fine place to run `pot up`.

## Remote development environments

Okteto, Coder, Gitpod (now Ona), GitHub Codespaces, DevPod, Eclipse Che / OpenShift Dev Spaces, Google Cloud Workstations, Daytona, Prized, Codex Cloud.

Move the machine, not just the code. Sync or clone into a remote container or VM and connect an editor over SSH or the web.

Good:

- Onboarding is solved. A new developer gets a working machine without installing anything.
- Consistency across a team, with a central place to patch images and templates.
- Cloud hardware: 32 cores, a GPU, fast network to internal services.
- Works from a tablet, and keeps running when the laptop sleeps.
- Codespaces, Gitpod, and DevPod share `devcontainer.json`; Coder and Okteto build on Kubernetes you already run.

Bad:

- Latency and network dependence. Every keystroke round trip, and no work in a tunnel.
- Cost is per hour and per seat, and idle time is billed. Codespaces is [$0.18/hour for 2 cores and 8 GB](https://aidtoolstack.com/blog/remote-development-environments), and org plans get no free quota.
- Admin burden moves, it does not disappear. Coder is a server, a database, an S3 bucket, TLS, and a Kubernetes cluster; plan days, not minutes.
- Environment duplication is expensive and slow. [Okteto's model](https://www.signadot.com/blog/telepresence-mirrord-okteto-alternatives/) deploys its own copy of every component per environment; cost and startup grow with concurrency, and keeping copies faithful to production is its own job.
- Okteto's deployment-swap model affects everyone who uses that workload while you work, and inheriting production secrets, configmaps, and volumes makes environments hard to reset.
- The open-source licence is narrower than it looks: the [Apache-2.0 Okteto CLI covers only the `development` section of the manifest](https://www.softwr.com/software/okteto); build services, users, catalogues, and observability are commercial.
- DevPod is client-only and pleasant, but [its Kubernetes provider has been without a release since February 2025](https://prized.dev/docs/gitpod-ona-alternatives), and Crystal, Vibe Kanban's hosted service, and Terragon all shut down or changed hands in 2026. This category churns.

Against pot, a remote dev environment does not give you:

- Pre-push, pre-commit verification of the composed stack. Preview environments run after a push, on the branch the forge knows about. The failure you wanted to catch was in the local loop.
- A per-task boundary that is cheap to create and destroy many times an hour. Workspaces are per developer or per PR, not per attempt.
- Local secrets, local data, offline work, or a machine you own.
- Anything about *your* repo topology. Multi-repo checkout is still a script, a devcontainer with `git clone` in it, or a CI job.

pot's answer is the opposite trade: keep the inner loop local, make the local loop cheap enough to run per task. That is why `pot up` is seconds when the profile is warm and the repos are cloned.

## Kubernetes preview environments

Signadot, Garden, Tilt, Skaffold, vCluster, Uffizzi, Release, Coherence, Lapdev, Telepresence, mirrord, DevSpace.

Three models: a full stack per namespace, a virtual cluster per PR, or request-level routing onto a shared baseline. [Signadot's numbers](https://bex.co/blog/2026/09/19/vcluster-vs-signadot-vs-full-stack-copy-preview-environments) are the useful comparison: full-stack copy costs about 2 vCPU / 4 GB and supports single-digit concurrent PRs; routing costs a quarter of that and supports dozens on the same fleet.

Good:

- Reviewers get a live URL without running anything.
- Request-level routing tests against *real* dependencies, with real data, at marginal cost.
- One model for CI, PR review, and (increasingly) agent tasks.
- Namespace-per-branch is easy to explain and easy to isolate.

Bad:

- Full-stack duplication is the cost problem the team was trying to escape. [Brex reportedly cut preview cost 99%](https://www.signadot.com/articles/signadot-vs-garden-io/) by moving off namespace copies, which tells you what the namespace copies were costing.
- Routing needs every service to propagate a routing header, a service mesh or proxy in the path, and an explicit plan for stateful side effects: schema changes, queue messages, caches.
- Per-service configuration is another artifact to maintain (`garden.yml`, Tiltfile, `okteto.yaml`, Skaffold config), and it drifts from the production manifests.
- The tools themselves are consolidating: Skaffold is [scheduled for archival in January 2027](https://www.signadot.com/comparison/garden/), Garden ships security patches only since February 2026, and Tilt is reported to be in maintenance mode after the Docker acquisition.
- A cluster is required, plus an owner, plus a monthly bill.

Against pot, preview environments do not give you:

- A local loop. They start where pot stops: after the code is pushed.
- Debugging. Attaching a debugger to a routed request is possible and rarely pleasant.
- Anything for the developer who is not on Kubernetes. Most stacks pot is for are Nix projects, not deployments.

## Worktree and agent orchestrators

worktrunk, workmux, gwq, Conductor, Claude Squad, CCManager, cmux, Vibe Kanban, Nimbalyst (Crystal's successor), Superset, Maestro, Sculptor, repoweave, container-use, and the native `claude --worktree` / Codex worktree flows.

This is the category pot lives in, and the comparison that matters most.

worktrunk is the layer pot used to build on: `wt switch --create`, `wt list`, `wt remove`, hooks, `hash_port`, and copy-on-write build caches on APFS, btrfs, and XFS. Since 0.5.0 pot manages its thread worktrees with git directly and copies seed files itself, reflinking on the same filesystems; git-twig, linked into pot, creates worktrees when `worktree_backend = "twig"`. The reasons are in [ADR 0001](adr/0001-pot-owns-worktrees-through-git.md).

Good:

- Worktrees make parallel work affordable: one object store, many checkouts.
- These tools remove the branch-name-three-times friction and add review UX, diff panels, and agent launching.
- Hooks handle `.env` copying, `node_modules` symlinking, and dev server startup.
- Some add real isolation: Container Use gives each environment a container and a branch; Sculptor runs containers; Conductor Cloud runs Vercel sandboxes.
- repoweave extends the worktree idea across repos, which is the same insight pot has.

Bad:

- Nearly all of them assume one repo. Multi-repo is a manual `for` loop, and the task id stops matching across repos the moment one repo is skipped.
- They isolate files, not the runtime. [Worktrees share ports, the Docker daemon, local databases, hooks, `~/.gitconfig`, credentials, and CPU/RAM](https://sandboxer.com/guides/git-worktrees-or-one-vm-per-agent.md). Two worktrees that both run `npm run dev` fight over 3000, and the workaround is per-tool port arithmetic (`CONDUCTOR_PORT` hands out ten, worktrunk has `hash_port`).
- dev server and process survive the worktree. Merge the branch, delete the worktree, and the server is still listening from a deleted directory. Orchestrators answer with hooks; hooks are opt-in and per tool.
- One UI per tool. A desktop app (Conductor, macOS only), a TUI (Claude Squad, tmux plus `gh`), a kanban board (Vibe Kanban), an MCP server (Container Use). None of them is a CLI you can put in a CI job or hand to an agent as a text interface.
- `node_modules` per worktree. pnpm's global virtual store softens it; a 750k-file tree still needs a per-worktree install, and the [accepted workaround is a pool of recycled worktrees](https://daveschumaker.net/use-git-worktrees-they-said-itll-be-fun-they-said/).
- The category churns hard. Crystal was deprecated in February 2026, Bloop shut down in April 2026 and Vibe Kanban became community-run, Terragon shut down in early 2026, Conductor is closed source and macOS-only.

Against pot, a worktree orchestrator does not give you:

- Composition. It knows one repo, so it cannot give you one branch in three repos, one profile over three checkouts, and one process manager for the result.
- A CI story. `pot ci` runs the same profile from the profile directory with canonical inputs and no overrides. A worktree app has no notion of "the same environment, verification mode."
- A manifest. pot's repo set, refs, and profiles are one reviewed file; an orchestrator's config is per-repo hooks.
- Predictable subprocesses. pot passes every worktree path and branch to git explicitly and reads only porcelain output, so a user's aliases or worktree-path settings cannot change where `pot` puts things, which matters when an agent runs it.

repoweave is the closest neighbour and the fair comparison: it has the multi-repo manifest and the cross-repo workweave. It stops at the toolchain pin and leaves the runtime to `devcontainer.json` or `.mise.toml`. pot's bet is that the runtime is the hard part in a multi-repo stack, so pot owns the devenv invocation and nothing else.

Container Use is the other neighbour: one container, one branch, one agent, observable and disposable. It solves untrusted code and inspection; it does not solve "three repos that only work together." A pot thread inside Container Use is the obvious combination.

## Toolchain reproducibility alone

devenv, Nix flakes, devbox, mise, asdf, Flox, `.envrc` + direnv.

Good:

- Reproducible toolchains, pinned by lockfile.
- devenv adds services with readiness probes, automatic port allocation, a native process manager, tasks, and file watching. It is most of a dev environment.
- Nix gives you a store, so ten worktrees share one build cache instead of ten `node_modules` trees.

Bad:

- A devenv project is one directory. It has no concept of "these three checkouts are one stack," no per-task project, and one process manager per project directory.
- Compose the stack by hand and you write symlinks or relative `path:` inputs, which is exactly the fragile setup pot replaces.
- `devenv up` in the profile directory shares one process manager and one port allocation across every task. Two tasks, one manager, one set of ports.

This is the layer pot composes rather than replaces. pot adds one thing devenv does not have: a project directory per thread, with the profile's inputs overridden to that thread's worktrees.

## Plain scripts and process managers

`make`, `just`, `tmuxinator`, `overmind`, `hivemind`, `process-compose`, a `bootstrap.sh` in the wiki.

Good:

- No new tool, no new syntax, no adoption cost.
- Total control, and everyone can read it.
- Works with anything.

Bad:

- N repos × M tasks, hand-maintained. Three repos and three tasks is nine checkouts, nine branch jugglings, and nine chances for drift.
- The script knows how to start things and not how to stop them. Cleanup is `rm -rf` with no check for unmerged commits or a running process manager.
- No machine-readable status. "Which thread is on which branch, and is anything dirty?" is a `for` loop you write again every time.
- The instructions in the README are the specification, and they drift from what people actually do.

Against pot, a script gives you no identity, no derived state, no refusal to destroy work, and no output an agent can parse.

## Full VM per task

Lima, Colima, OrbStack, Tart, Vagrant, `nixos-shell`, Multipass, UTM.

Good:

- Complete isolation, including kernel, Docker daemon, and home directory.
- Works when the task needs a different OS or system services.
- Snapshot and clone make a warm base cheap.

Bad:

- Every VM is a machine to provision: repos, secrets, toolchain, editor, ports.
- Boot and provisioning are minutes, not seconds, unless you snapshot and clone, which is its own workflow.
- The host and the guest diverge. That is the point, and it is also the source of every "why does it work there" bug.
- Cost is RAM and disk per task, on a laptop that is already running an editor, a browser, and an agent.

pot inside one VM is a good answer for untrusted work. pot's thread layout does not need one VM per task, because threads already do not share ports or process managers; they do share a UID, so the VM is the trust boundary, not the task boundary.

## The issues pot solves

Beyond the four pain points that started this (fast setup, multi-component change, testing across worktrees, cleanup), these are the recurring failures in the setups above and what pot does about each.

1. **Task identity is implicit.** Branch names diverge per repo, or one repo is forgotten. pot makes the thread the identity: one branch name, `stack/<thread>` by default, in every repo of the profile. git forbids the same branch in two worktrees of one repo, so the branch *is* the thread id, and it cannot be half-applied.

2. **Every task needs the same setup ritual, and the ritual drifts.** pot takes a profile, not a checklist. Missing canonical clones are created, worktrees are created or resumed, the project directory is prepared, and the terminal is handed to devenv.

3. **Runtime collision between tasks.** Two checkouts, one port 3000, one Postgres, one process manager. pot gives each thread its own devenv project under `.pot/threads/<thread>`, so `.devenv`, `devenv.lock`, the manager socket, and devenv's automatic port allocation are per thread. Two threads of one profile run at the same time.

4. **The local loop and CI describe different environments.** Compose plus a CI image, or a devcontainer plus a pipeline. pot has one profile and two modes: `pot up` composes it with per-thread overrides, `pot ci` runs `devenv test` in the profile directory with no overrides. If the profile is wrong, both modes are wrong the same way.

5. **The effective machine state is unknowable.** Symlinks, exported variables, and "which checkout is live" live in someone's shell history. pot keeps no state file; `pot status` derives the truth from the directories that exist plus `git worktree list` and `git status` porcelain output, so it cannot report a state that is not on disk.

6. **No machine-readable view for agents.** A human table is not an interface. `pot status --json` is one array; `pot doctor --json` is one report; progress goes to stderr and results to stdout; `POT_QUIET` and `POT_NO_TUI` make a log read as text. pot is designed to be driven by an agent, not only by a person.

7. **Preconditions are discovered one failure at a time.** `pot doctor` checks `pot.toml`, git 2.38+, devenv 2.4+, Nix with flakes, profile directories, and canonical clones, then names the command that fixes each failure. The failure mode is a list, not a stack trace.

8. **Half-built state after a failure.** The third repo fails to clone and nobody knows what exists. pot refuses to write any worktree before the profile is valid, reports which repos were materialized, and because state is derived, the next `pot up` resumes instead of replanning.

9. **Cleanup deletes work.** `rm -rf`, `git branch -D`, `docker system prune`. pot refuses to remove a thread with dirty worktrees, commits not yet on the repo's ref, or a running process manager. A branch squash-merged into the ref counts as merged, so cleaning up after an MR lands needs no `--force`. `--force` exists and is explicit. Cleanup also removes the per-thread devenv project, which is the part a `rm -rf` script forgets.

10. **Cleanup leaves the runtime behind.** Worktree removed, dev server alive, port held, database container running. `pot down` stops the thread's manager and keeps the worktrees; `pot clean` refuses while the manager runs. Stop and delete are separate verbs.

11. **Global configuration changes tool behaviour underneath you.** A tool's user config can change where worktrees land. pot names every worktree path and branch explicitly and parses only git's porcelain output, so an agent's `pot` puts threads where CI's `pot` does.

12. **Cross-cutting artifacts have no home.** Stack scripts, profiles, agent instructions, and compose files end up in whichever product repo was convenient, or in a wiki. pot gives them one: `pot.toml` and `profiles/<name>/` at the stack root, reviewed like code.

13. **N repos × M tasks is a matrix nobody tracks.** `threads/<thread>/<repo>` and `repos/<name>` make it a lookup instead of a convention, and `pot ls` lists the profiles and the threads that exist.

14. **Resuming is a separate feature.** pot resumes a thread whose branch already exists, detected from `git show-ref`, and resumes a worktree already registered at the planned path; a worktree on another branch, or the branch checked out elsewhere, stops the run with the path named. The same command creates and resumes.

15. **Onboarding a second machine is a page of instructions.** `pot doctor`, `pot up`. The manifest is the documentation, and `pot clone` can materialize the repo set without starting anything.

16. **Nobody owns the composed stack.** Each repo's CI is green while the combination is broken. `pot ci` runs the profile over canonical refs, which is the only job that can catch "the API change is in one MR and the client change is in another."

17. **Tools answer the wrong question.** Compose answers "which services?" A monorepo answers "which sources?" A sandbox answers "how much do I distrust this code?" Worktree apps answer "which agent?" pot answers "what is one task, across all of it?" That is the question a stack of repos forces you to ask.

18. **Cost per task.** Remote environments bill per hour; VMs bill RAM and disk. A stopped pot thread costs the worktrees and the devenv project, and nothing runs.

## Where pot is the wrong tool

- **Untrusted code.** Threads share your user, home directory, credentials, and Docker daemon. pot is not a sandbox. Put a VM or a sandbox around it.
- **Atomic cross-repo merge.** pot is explicit: integration is per-repo MRs, and a cross-repo merge is a non-goal. If you need one reviewable change across repositories, you need a monorepo.
- **Review and agent UX.** No diff panel, no chat, no task board, no agent launcher. `wt switch -x claude` and Conductor are better at that, and pot composes with them.
- **Remote execution and sharing.** No daemon, no multi-machine state, no team dashboard. pot is a local CLI.
- **Windows.** The stack assumes a Unix-like host and Nix.
- **Cold start.** The first `pot up` on a host evaluates the profile and builds the shell. That is devenv and Nix, and pot can only report it. Later threads with a warm store are fast; a new dependency is not.
- **Dependency installs per thread.** pot makes each thread a real checkout, so `node_modules`, `.venv`, and `target` are per thread unless your toolchain shares a store. Nix and pnpm do; a naive `yarn install` does not.
- **Kubernetes fidelity.** If the thing you need to test is scheduling, ingress, or a service mesh, you need a cluster, not a devenv profile.
- **Preview environments for reviewers.** pot is pre-push. Reviewers need a URL, and that is Signadot, Release, or a namespace per PR.

## What the benchmark says

[benchmark.md](benchmark.md) measures the demo stack instead of arguing about it. `tests/bench.sh` splits the cost by owner, so a number can be attributed rather than defended. One run, five samples, one host:

- pot's own work is **252 ms** for three worktrees and a project directory. Plain `git worktree add` is **82 ms**. The orchestration is fast and it was never the bottleneck.
- one thread is **11.18 GB**, of which **10.0 GiB** is per-worktree cargo targets and **373 MiB** is per-worktree `node_modules`.
- a profile that sets `copy_ignored_from` seeds each new thread from a warm one: **14.6 GB** of dependencies and build output arrive in **0.8 s** at **no measurable disk cost**, because the copy reflinks on btrfs.
- the same copy does **not** remove the Rust compile. Cargo keys artifacts by package path, so the workspace crates rebuild even though their `target/` was copied.
- building the runtime with Nix instead of cargo does: **3.04 GB and 40 s** per thread becomes **12 MB and 5.4 s**, because Nix hashes content instead of paths. The edit loop reverses (11 s cargo vs 43 s Nix), so the split is Nix for what you consume, cargo for what you change.
- `pot clean` reclaims **21 MB** in **1.3 s** and leaves **zero** directories, worktrees, or branches.
- two threads need roughly **25 GB** free without a seed, and about **25 MB** with one.

That supports the fast-setup claim, turns the disk ceiling into a solved problem, and leaves the build as the real cost. "Sharing build outputs" is true of `node_modules` and of the bytes on disk; it is not true of Cargo's compile step.

## Choosing

| If the pain is | Use | pot helps by |
|---|---|---|
| Cross-repo changes must land together | Monorepo | Nothing. Merge the repos. |
| Many repos, separately owned, one working tree | repo / vcstool / repoweave | Adding the runtime and the task boundary those tools stop short of |
| Services need real versions | Compose or devenv services | Giving each thread its own project, ports, and manager |
| Agents run untrusted code | MicroVM or sandbox | Running inside it, and composing the stack for it |
| Onboarding and fleet consistency | Coder / Codespaces / DevPod | Keeping the inner loop local and cheap |
| Reviewers need a live URL | Signadot / Release / namespaces | Running the same profile pre-push |
| Many agents, many branches, one repo | worktrunk / Conductor / Container Use | Adding the other repos and the composed runtime |
| Reproducible toolchain | devenv / Nix / devbox | Adding threads, profiles, and cleanup on top |
| A `bootstrap.sh` and a wiki page | pot | Replacing both with a checked manifest |

The short version: **a monorepo makes one repo out of many; pot makes one task out of many repos.** The first is a source decision. The second is a runtime decision, and it is the one that gets skipped.
