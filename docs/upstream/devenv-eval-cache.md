# Eval cache is keyed on the project root, so identical projects re-evaluate

## Summary

Two checkouts with identical content evaluate from scratch because the eval
cache key is derived from the serialized Nix args, which contain the absolute
project root, dotfile directory and runtime directory. On a warm store a new
checkout pays 4.6-5.9 s for `print-dev-env`; the same project's second call
costs 0.21-0.26 s.

The common case is a tool that materialises one project directory per parallel
task (per git worktree, per agent thread). Each directory holds the same
`devenv.nix`, the same `devenv.yaml` and the same locked inputs, so there is
nothing new to evaluate, yet every directory is a cache miss. Sharing one
directory across tasks does hit the cache, but then ports, the process manager
and service state collide.

## Environment

| | |
|---|---|
| devenv | 2.4.0 (measured); patch below is against `main` at `3293d16`, `Cargo.toml` version 2.4.1 |
| Nix | Lix 2.95.4 |
| OS | NixOS, btrfs |
| CPU | 32 cores |
| nixpkgs input | `github:cachix/devenv-nixpkgs/rolling` |
| store | warm, shell derivation already built |

## Minimal reproduction

Two directories with the same content at two paths:

```bash
mkdir -p /tmp/eval-cache/a /tmp/eval-cache/b
cat > /tmp/eval-cache/a/devenv.nix <<'EOF'
{ pkgs, ... }:
{
  packages = [ pkgs.hello ];
}
EOF
cat > /tmp/eval-cache/a/devenv.yaml <<'EOF'
inputs:
  nixpkgs:
    url: github:cachix/devenv-nixpkgs/rolling
EOF
cp /tmp/eval-cache/a/devenv.nix /tmp/eval-cache/a/devenv.yaml /tmp/eval-cache/b/

cd /tmp/eval-cache/a && time devenv print-dev-env > /dev/null   # cold: several seconds
cd /tmp/eval-cache/a && time devenv print-dev-env > /dev/null   # warm: a few hundred ms
cd /tmp/eval-cache/b && time devenv print-dev-env > /dev/null   # cold again, same content
```

The same effect appears when the only difference is the *input* location. This
is the invocation shape that exposes it (a shared profile directory, one input
checked out per task, one project directory per task):

```bash
devenv --from path:/path/to/profile -o repo path:/path/to/worktree-a up
devenv --from path:/path/to/profile -o repo path:/path/to/worktree-b up
```

`devenv info` shows a `narHash` for the flake inputs and none for the `-o`
input (`repo: path:/path/to/worktree-a`), so the lock alone does not identify
it.

## Measurements

All on the same host, warm store, same profile. `print-dev-env` wall time,
three runs each.

| Scenario | Time |
|---|---|
| New project directory, first `print-dev-env` | 4.85-5.85 s |
| Same directory, second call | 207-258 ms |
| Copy a warm project's `.devenv` into a new directory | 4.60 s |
| Copy `.devenv` with identical content **and** identical mtimes, different path | 4.65 s |
| Identical `/nix/store` path as the input (`-o repo path:/nix/store/<hash>-repo`), different project root | 4.58 s |
| Two projects share `DEVENV_ROOT` (and therefore `.devenv`) | 1.37 s |
| `cachix.enable = false`, new project directory | 3.66-3.84 s |

The last two rows matter:

* Sharing the root is the only row that actually reuses the evaluation, and it
  is unusable: with a shared root both projects report the same runtime
  directory, both bind the same allocated port (`api:7443`), and `down` in one
  project stops the other.
* `cachix.enable = false` removes about 1.2 s of narinfo lookups for
  per-project artifacts that can never be in a cache. It is a workaround, not
  a fix: the remaining 3.7 s is evaluation.

`DEVENV_PROFILE` is the same store path for both projects, so the shell is not
being rebuilt per project. Only the evaluation is repeated.

Editing a source file that is not part of the devenv configuration (for
example a README in an input checkout) does not invalidate the cache, so the
cache is not being conservative about arbitrary input content either. It is
missing because of the path, not because it cannot prove the content equal.

## Trace breakdown

`devenv --trace-to pretty:stderr`, one new project directory:

```
validating lock: 1.25 s
configuring shell: 3.89 s
  checking shell evaluation cache / evaluating shell: 3.71 s
  realizing shell derivation: 1.85 s
  selecting shell drvPath: 0.82 s
  extracting shell environment: 0.68 s
```

## Expected vs actual

Expected: a project directory whose configuration, lock and input contents
match another project directory reuses the cached evaluation; only the paths
that are genuinely local to the project (state, runtime, ports) differ.

Actual: the evaluation runs again. The cache holds an entry for the other
directory, but it is filed under a key derived from the absolute paths, so it
is never found.

## Proposals

### A. Let the caller separate the evaluation root from the runtime roots

`DEVENV_STATE` and `DEVENV_RUNTIME` are computed from `DEVENV_ROOT` and are not
read from the environment. On `main`, `resolve_runtime_dir` derives the runtime
directory from the dotfile path and there is a test asserting that
`DEVENV_RUNTIME` is ignored (`resolve_runtime_dir_ignores_devenv_runtime` in
`devenv-core/src/paths.rs`).

Honor `DEVENV_STATE` / `DEVENV_RUNTIME` from the environment, or add
`--state-dir` and `--runtime-dir`. A consumer can then point one evaluation
root at many task directories, keeping `.devenv` shared (a cache hit, measured
at 1.37 s) while state, runtime sockets, ports and the process manager stay
per task.

This is the proposal that restores isolation for the case in the summary. It
needs one more thing to work: the state and runtime paths must not
participate in the eval-cache key and must not be baked into the evaluated
environment, or overriding them turns the hit back into a miss. Today both are
fields of `NixArgs`, so the override has to happen after the key is computed,
or those values have to be exported in Rust instead of being evaluated in Nix.

### B. Key the eval cache on the resolved input identity

Compute the key from what is actually evaluated instead of where it lives:

* the resolved inputs, including the `narHash` of path inputs (the lock has no
  hash for `-o path:...` today, so this has to be filled in when locking);
* content hashes of the local configuration (`devenv.nix`, `devenv.yaml`,
  `devenv.local.*`, imports);
* everything else already in the key: module options, profiles, secrets,
  nixpkgs configuration, primop state.

The cached payload then has to be stored relative to the project root and
relocated on read, because the evaluated shell environment contains
`DEVENV_ROOT`, `DEVENV_DOTFILE`, `DEVENV_STATE` and `DEVENV_RUNTIME` as
absolute strings. Input paths recorded for validation need the same
relocation. Entries that own allocated resources (the port allocator) must stay
bound to the checkout that allocated them, otherwise two tasks replay the same
port.

A patch along these lines is at the end of this issue. It is smaller than A and
solves the evaluation cost, but it does not solve the isolation problem for
projects whose evaluation allocates ports: those entries stay per checkout by
design, so tasks that allocate ports still re-evaluate. A is the more useful
change.

## Alternatives considered

| Approach | Why it does not work |
|---|---|
| Copy `.devenv` from a warm project | 4.60 s, no gain. Rows are keyed by the source project's paths. |
| Copy `.devenv` and preserve mtimes | 4.65 s, no gain. The mtimes are not the problem. |
| Point the input at one shared `/nix/store` path | 4.58 s. The project root is still part of the key. |
| `flake: true` on an input | No effect: `-o` injects `path:`, and the input is locked as a bare path without `narHash`. |
| Stable symlink or bind mount to one canonical path | Works in principle, but either needs privileges or user namespaces, hides the real path from `git`, editors and the shell prompt, and still shares state/runtime unless those are separated. |
| Share `DEVENV_ROOT` | 1.37 s, but ports, state and the process manager collide; `down` in one project stops the other. |
| `cachix.enable = false` | Saves about 1.2 s of narinfo lookups for artifacts that cannot be cached. Does not touch evaluation. |

## Acceptance criteria

1. Two project directories with the same configuration, lock and input content
   produce one evaluation: the second `print-dev-env` completes within about
   twice the same-directory warm time (target: under 500 ms; measured warm
   time is 207-258 ms).
2. Isolation is preserved: each directory reports its own state and runtime
   directory, allocates its own ports, and `down` in one does not affect the
   other.
3. Invalidation still works: changing `devenv.nix`, `devenv.yaml`, the lock, or
   the content of a tracked input re-evaluates; reverting the change produces a
   hit again.
4. No result is reused when the absolute path affects it. A configuration that
   hashes the root path into a derivation must re-evaluate rather than get
   another project's derivation. If this cannot be detected cheaply, a
   documented opt-in is acceptable.
5. Covered by an automated test (two roots, one entry, plus the negative cases
   from 2 and 4).

## Patch

`devenv-eval-cache.patch` implements proposal B against `main` at `3293d16`:

* `devenv-core/src/relocate.rs` (new, registered in `devenv-core/src/lib.rs`):
  `ProjectPaths`, which replaces the project root, its dotfile/lock/temp paths
  and the runtime directory with fixed placeholders in text and in paths, and
  back.
* `devenv-nix-backend/src/backend.rs`: the cache key is computed from the
  serialized Nix args after relocation, so two checkouts of the same content
  produce the same key; the caching service is given the checkout's
  `ProjectPaths`.
* `devenv-eval-cache/src/caching_eval.rs`: stored JSON is written with
  placeholders and restored to the reading checkout's paths; input paths are
  relocated before validation; entries that own resource allocations are not
  replayed into another checkout.
* `devenv-eval-cache/src/db.rs` and a new migration: `cached_eval.root` records
  which checkout wrote an entry. Rows from older versions are dropped once,
  because their keys embedded absolute paths and can never be hit again.
* `devenv/src/reload/owner.rs`: watch paths are relocated for the shell's own
  checkout.

## Verification

What I ran, in a clean clone with the patch applied:

* `cargo check -p devenv-core -p devenv-eval-cache`: clean.
* `cargo test -p devenv-core --lib relocate`: 7 passed.
* `cargo test -p devenv-eval-cache --lib`: 61 passed, including two new tests
  (an entry written for one root is relocated and hits from another root; an
  entry that owns an allocated port is not served to another root).
* `git apply --check` against a fresh clone of `main`: clean.

What I did not run:

* `cargo check -p devenv-nix-backend` and `-p devenv` do not build outside
  devenv's own build environment (they need `pkg-config` and the Nix C++
  libraries), so the backend and reload changes are reviewed but not compiled
  here.
* No end-to-end timing with the patch applied.
* The port-owning path is covered by a unit test, not by running two tasks
  with services.

Known limitation of B: relocation is textual. If a module hashes the absolute
project path into a value, the relocated result is wrong for the other
checkout. The patch documents this; acceptance criterion 4 is not fully met by
it.
