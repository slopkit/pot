# Benchmarking pot

`tests/bench.sh` measures what a thread costs: wall time, memory, and disk, against a real stack. It exists so claims like "seconds, not minutes" and "two threads can run at once" are numbers with a method behind them, not adjectives.

The base is a real stack, not a fixture: `stack-agency`, three repos (`rig` Rust, `agency` Node, `ui` Node), four processes, a Rust build and two `npm ci` runs. A throwaway two-repo fixture would measure git and nothing else.

## Why phases

A thread's cost has four layers owned by three different things. Reporting one number hides all of them.

| Phase | Owner | What it includes |
|---|---|---|
| `plan` | pot | manifest parse, argv assembly, read-only `git worktree list` |
| `clone` | git + network | canonical clones, once per stack |
| `worktree` | pot + git | one worktree per repo, branch creation, `.pot/threads/<t>` |
| `up` | devenv + the stack | evaluation, Nix, `npm ci`, `cargo build`, process start |
| `resume` | devenv | restarting a stopped thread |
| `residency` | the machine | PSS and available memory with K threads up |
| `worktree-clean` | pot + git | removing worktrees, branches, project dir |

`worktree` runs with `POT_DEVENV=/bin/false`, so devenv fails immediately after pot has done its own work. That isolates pot's cost from devenv's. The exit status is 1 by design; the phase asserts that the worktrees exist anyway.

`worktree-manual` is the control: plain `git worktree add -b` per repo, no pot, no project directory. It answers "is this just a wrapper around git?" with a number.

## Method

- **Local remotes by default.** Manifest URLs are rewritten to `file://<base>/repos/<name>`, so clone time excludes the network. `--network` uses the real URLs. Both are reported; only the local one is comparable across runs.
- **Readiness** is HTTP, not a log line. Ports come from `devenv processes list` for the thread project; `first_ready` is the first port that answers, `all_ready` is every listed port answering. `all_ready` therefore includes the Rust runtime, which is the expensive one.
- **Memory** is PSS from `/proc/<pid>/smaps_rollup` summed over the process tree rooted at `pot up`, with RSS as a fallback. PSS divides shared pages; RSS double-counts them.
- **Disk** is `du -sb` (apparent bytes), reported per component. `observe` breaks an existing thread into cargo targets, `node_modules`, and devenv state, because the total is not actionable without that split.
- **Clean** is checked, not assumed: the thread directory, the project directory, each repo's `git worktree list`, and each repo's `stack/<thread>` branch.
- **Residency** stops before the machine swaps. It stops adding threads when `MemAvailable` falls below `--min-avail-mb` (default 2 GiB) and never drives the machine into swap. A swap-driven run measures the kernel, not pot.
- **Disk gate.** `up`/`resume`/`residency` project per-thread bytes from the largest existing thread in the base (or 12 GiB when there is none) and refuse to start without space. `--force-disk` overrides; a full disk is the one failure mode that breaks a stack mid-run.

## Running it

```console
$ bash tests/bench.sh                    # disk-safe: observe, plan, clone, worktree, manual, clean
$ bash tests/bench.sh --samples 10
$ bash tests/bench.sh --full             # + up, resume, residency
$ bash tests/bench.sh --base ~/Projects/stack-agency --keep --json results.json
```

`POT_BIN` selects the binary: the repo's release build, then debug, then `pot` on `PATH`. The `copy` phase runs only when the base profile sets `copy_ignored_from`; it times one `pot up` with devenv stubbed, so its time includes creating the worktrees.

The work directory is removed on success and kept on failure. Raw samples are TSV; `--json` writes a document with `meta`, `timing`, and `samples`.

## Results

One host, one stack, 2026-11-15. Linux 7.2.15-zen1, 32 CPUs, 61,916 MB RAM, 30,957 MB swap, btrfs. pot 0.2.0, which ran worktrees and the seed copy through worktrunk 0.80.0; devenv 2.4.0, Lix 2.95.4. Nix store warm; five samples.

| phase | min | median | max |
|---|---:|---:|---:|
| plan | 136 ms | 137 ms | 170 ms |
| clone (local remotes) | 417 ms | 432 ms | 477 ms |
| worktree (pot, devenv stubbed) | 249 ms | 252 ms | 305 ms |
| worktree-manual (git ×3) | 80 ms | 82 ms | 88 ms |
| clean | 1.2 s | 1.3 s | 1.4 s |

| item | bytes | note |
|---|---:|---|
| canonical repos | 42.7 MB | shared by every thread |
| one thread's checked-out source | 21.0 MB | after worktree creation |
| clone | 39.5 MB | each sample re-cloned from local repos |
| clean reclaims | 21.1 MB | back to the clone-only state, 0 leftovers |
| one full thread | 11.18 GB | 10.0 GiB cargo targets, 372.7 MiB `node_modules`, 307 KiB devenv |

Copy from a warm seed thread (`--copy`, thread `agency` → a fresh thread):

| repo | time | apparent | real (`df` delta) |
|---|---:|---:|---:|
| rig | 461 ms | 11.59 GB | 0 B |
| agency | 230 ms | 259 MB | 68 KiB |
| ui | 101 ms | 161 MB | 0 B |

What the numbers say:

- **pot's own work is a quarter of a second.** Creating three worktrees, three branches, and the thread project directory takes 252 ms. Plain `git worktree add` takes 82 ms. pot's overhead over a hand-rolled script is about 170 ms per thread.
- **The setup step was never the bottleneck.** The same thread's build output is 11 GB. `runtime-rs/target` (5.1 GB) and `rig-cli/target` (5.0 GB) are per worktree; `node_modules` (373 MiB) is per worktree.
- **Copying a seed thread moves the disk cost to zero.** 14.6 GB of build output and dependencies arrive in 0.8 s and cost no measurable disk, because the copy reflinks per file on btrfs (worktrunk's copy at the time; pot's own copy reflinks the same way since 0.5.0). This is the feature `copy_ignored_from` exposes. Without a seed thread, that 14.6 GB is duplicated per task until the disk fills.
- **Copying does not make a Rust build disappear.** After the copy, a real `pot up` still wrote more than 2 GB and 60,922 files into the thread within 180 s, and relinked both Rust binaries. Cargo keys artifacts by package path, so the same crate in a different worktree is a different package: third-party dependencies survive the copy, the workspace's own crates rebuild. The copy saves the *disk* duplication; it does not save the *compile*.
- **`node_modules` is the clean win.** The profile skips `npm ci` when `node_modules` exists, so a copied `node_modules` is a real installation skip. That is 373 MiB of the thread and a `npm install` per task.
- **Clean is honest.** 21 MB reclaimed, zero directories, worktrees, or branches left behind, 1.3 s.
- **Two full threads need ~25 GB free without a seed**, and about 25 MB with one. The gate refused `--full` on this host (2.4 GiB available) rather than fill the disk, which is the resource ceiling in one line.

## Nix-built runtime vs cargo-built runtime

The same single-process profile (`rig` only, runtime on an allocated port), once with `cargo build` in the worktree and once with `crane`:

```nix
craneLib = inputs.crane.mkLib pkgs;
runtimeArgs = {
  src = craneLib.cleanCargoSource "${toString inputs.rig}/runtime-rs";
  pname = "rig-runtime"; version = "0"; strictDeps = true;
  doCheck = false; cargoExtraArgs = "-p rig-runtime";
};
runtime = craneLib.buildPackage (runtimeArgs // {
  cargoArtifacts = craneLib.buildDepsOnly runtimeArgs;
});
```

| run | time to runtime ready | thread bytes | `target/` | runtime closure |
|---|---:|---:|---:|---:|
| cargo, fresh thread | 39.7 s | 3.04 GB | 3.02 GB | — |
| cargo, second thread | 40.8 s | 3.04 GB | 3.02 GB | — |
| crane, first thread | 5.5 s | 12.4 MB | 0 | 86.4 MB |
| crane, second thread | 5.4 s | 12.4 MB | 0 | shared |
| crane, cold build (once) | 4 min 02 s | — | — | — |
| edit one crate, cargo | 11.4 s | — | — | — |
| edit one crate, crane | 42.8 s | — | — | — |

- **A new thread costs 3 GB and 40 s with cargo, and 12 MB and 5.4 s with Nix.** The cold Nix build is four minutes, paid once per lockfile and source; every later thread is a store hit because Nix keys derivations on content, not on the worktree path. Cargo cannot do this: its package ID contains the path, which is why the seed-copy experiment still rebuilt.
- **The edit loop reverses.** After changing one line, cargo rebuilds incrementally in 11 s; crane re-evaluates, rebuilds the changed crate in the sandbox, and relinks in 43 s. Use Nix for the runtime you consume, cargo for the crate you are actively changing.
- **The store closure is 86 MB** for a stripped release binary, against 3 GB of debug `target/` per thread. The disk argument is settled at this layer too.
- The runtime started and served from the store path in both crane runs; no `target/` directory exists in either thread.
- **The crane edit cost is the workspace, not dependencies.** A one-line edit rebuilt `rig-core`, `rig-runtime-core`, and `rig-runtime` — three crates from scratch — with zero dependency builds (`cargo-package` count: 0) and a 32 s build phase. `buildDepsOnly` caches dependencies only, by design; the workspace crates are compiled by the app derivation every time.
- **The build profile barely matters for edits.** `cargoBuildCommand = "cargo build"` (debug) gives a 95 s cold build instead of 4 m 02 s and a 106 MB binary instead of 26 MB, but the edit is still 36.3 s to ready versus 41.1 s for release. Release is the better default for a runtime you consume.
- The edit floor is why cargo keeps a role: it rebuilds one changed crate incrementally in 11 s, because its `target/` holds the unchanged workspace crates. Nix does not keep that intermediate state. Per-crate derivations (crate2nix) could, but measured 49 s in release.

## crane vs crate2nix

The same `runtime-rs` workspace, built three ways. crane uses `buildDepsOnly` + `buildPackage`; crate2nix generates a `Cargo.nix` and builds every crate with `buildRustCrate`.

| | crane | crate2nix |
|---|---:|---:|
| cold build | 4 min 02 s | 6 min 08 s |
| same source, different path | 1.1 s, identical store path | 1.1 s, identical store path |
| one-line edit, build only | 25.3 s | 49.0 s |
| output closure | 86.4 MB | 87.2 MB |
| per-thread `target/` | 0 | 0 |

- **Both get the important property**: identical content at a different path is the same store path, so a new thread is a pure hit. That is the thing Cargo cannot do.
- **crane wins the other two cases.** crate2nix rebuilds only the changed crate on an edit, but `buildRustCrate` compiles it at `opt-level=3`, `codegen-units=1`, with no incremental state, and pays a Nix derivation per crate on a cold build. With three workspace crates and one dominant binary, crate granularity buys nothing and costs time.
- **crate2nix adds a generated artifact to maintain.** `Cargo.nix` (692 KB here) plus `crate-hashes.json` must be committed and regenerated on every `Cargo.lock` change; it also resolved a git dependency during generation. crane needs no generated file — it reads the workspace directly.

crate2nix would win where the workspace has many small crates, most unchanged per edit, and the final link is cheap. That is not this stack.

## Hybrid: crane cold, mbx edits

Neither backend wins both cases, so a profile can pick per run:

| | new thread | first edit | later edits |
|---|---:|---:|---:|
| crane only | 5.4 s | 36-41 s | 36-41 s |
| mbx only | 31 s | 5.2 s | 1.9 s |
| hybrid | **6.5 s** | 27 s | ~2 s |

The hybrid evaluates the crane output path at run time (`nix eval … .outPath`, about 1 s, builds nothing) and execs it if the path is in the store; otherwise it runs `mbx build`. Interpolating the derivation into the environment forces the build instead, which is the trap. Recipe and code: [recipes/rust-builds.md](recipes/rust-builds.md).

`mbx gc` reclaimed 21.2 GiB from nine abandoned checkouts after the test threads were removed, so its store needs to be part of pot's cleanup path.

## Limits

- One host, one stack, one run. Absolute times move with CPU, disk, and Nix store warmth. The ratios (pot vs git, apparent vs real bytes) are the durable part.
- A cold Nix store is not measured. The first `pot up` on a new machine also downloads and builds the toolchain; that is bounded by the network and is a different experiment.
- `du` reports apparent size, not allocated size. On btrfs with reflinks the two differ by the whole copy, which is why the copy table reports both.
- PSS misses kernel memory and shared libraries mapped by non-descendant processes.
- `POT_DEVENV=/bin/false` measures pot's composition step. It does not measure devenv's evaluation, which is part of `up`.
- `--full` was not run to completion on this host: the copy makes the disk affordable, but the Rust rebuild still needs gigabytes and the host had 2.4 GiB. The partial run is what produced the 60,922-file figure.
- Copy time scales with file count, not bytes. 21k files of `target/` take longer than one 10 GB file.

## What to fix next, if the numbers matter

The benchmark points at the build, not at orchestration and not at disk.

- **Build the runtime with Nix, not cargo, when you consume it rather than change it — and use crane, not crate2nix.** Measured: 3.04 GB and 40 s per thread becomes 12 MB and 5.4 s, with an 86 MB shared closure. The cost is the edit loop (11 s cargo vs 43 s Nix), so keep both profiles if you iterate on the Rust code itself.
- **Do not copy `target/` for Cargo.** It is 10 GiB of reflinks that Cargo then ignores for the workspace crates. Add `target/` to the profile's `copy_exclude` or leave it out of `.worktreeinclude`; copy `node_modules` and the small caches, where the skip is real.
- **A shared `CARGO_TARGET_DIR` is not the fix either.** Cargo's package ID includes the source path, so two worktrees of one repo are two packages with two fingerprint sets. A shared directory would hold both and rebuild both. Nix is the layer that fixes this, because it hashes content.
- **The 4-5 s evaluation cost is upstream.** `DEVENV_STATE`/`DEVENV_RUNTIME` are derived from `DEVENV_ROOT` and ignored from the environment, and the eval cache is keyed on the root path. Issue text and a patch for `cachix/devenv` are in [upstream/devenv-eval-cache.md](upstream/devenv-eval-cache.md).
- **Scope the profile.** The honest lever on build time is not building `rig-cli` for a task that touches `agency`. That is a profile decision pot already supports (`[profiles.*] repos`), not a feature.
