# Rust builds: crane for cold threads, mbx for edits

A pot profile can build the same Rust binary two ways and pick at runtime:

- **crane** when the store already holds a build of this exact source, which is the case for a fresh thread at the base commit;
- **mbx** (`mr-boxington`) otherwise, which keeps Cargo's edit loop fast by restoring compiler outputs across worktrees.

The runtime reports `RIG_RUNTIME_VERSION`, and both paths must agree on it. The cargo/mbx path gets it from the repo's `.cargo/config.toml [env]`; the crane path cannot see that file, so the derivation passes it explicitly.

Both paths also compile the runtime with the repo's pinned Rust, which `rig` now pins to stable `1.99.0` through rust-overlay. The profile's nixpkgs ships the same stable release. If you need the exact rust-overlay toolchain rather than nixpkgs' build of it, override crane's toolchain with the same overlay rev and version the repo pins:

```nix
rustOverlay = import (builtins.getFlake "github:oxalica/rust-overlay/<rev>");
toolchain = (pkgs.extend rustOverlay).rust-bin.stable."1.99.0".default;
craneLib = (crane.mkLib pkgs).overrideToolchain (_: toolchain);
```

Keep that pin in step with `rig`, or put the profile under `rig`'s drift check.

pot needs no change. Everything lives in the profile.

## Measured

One runtime-only profile (`rig`), warm Nix store, 32 cores, `runtime-rs`:

| | new thread | first edit | later edits |
|---|---:|---:|---:|
| crane only | **5.4 s** | 36–41 s | 36–41 s |
| mbx only | 31 s | 5.2 s | 1.9 s |
| **hybrid** | **6.5 s** | 27 s | ~2 s |

The first edit in a crane-started thread pays mbx's cold build for that checkout: 431 dependency crates restore from mbx's store, the workspace crates and the link compile (about 20 s), plus devenv evaluation. Every later edit is warm.

`mbx gc` after the test run reclaimed **21.2 GiB** from nine abandoned checkouts, so per-thread build output does not accumulate if cleanup calls it.

## Profile files

`profiles/<name>/runtime.nix`:

```nix
{ crane, nixpkgs, srcPath }:
let
  system = builtins.currentSystem;
  pkgs = nixpkgs.legacyPackages.${system};
  craneLib = crane.mkLib pkgs;
  args = {
    src = craneLib.cleanCargoSource srcPath;
    pname = "rig-runtime";
    version = "0";
    strictDeps = true;
    doCheck = false;
    cargoExtraArgs = "-p rig-runtime";
  };
in
craneLib.buildPackage (args // {
  cargoArtifacts = craneLib.buildDepsOnly args;
  # The sandbox source is `runtime-rs` alone, so the repo-root VERSION is not
  # there. Pass the value explicitly — and only to the app derivation: adding it
  # to `args` changes the deps derivation and rebuilds every dependency.
  RIG_RUNTIME_VERSION = builtins.readFile (srcPath + "/../VERSION");
})
```

`profiles/<name>/run.sh` (executable):

```bash
#!/usr/bin/env bash
set -uo pipefail
src=$1
out=$(nix eval --impure --raw --expr "
  let
    crane = builtins.getFlake \"$CRANE_FLAKE\";
    nixpkgs = builtins.getFlake \"$NIXPKGS_FLAKE\";
    f = import $CRANE_RUNTIME_NIX;
  in (f { inherit crane nixpkgs; srcPath = \"$src/runtime-rs\"; }).outPath" 2>/dev/null || true)
if [ -n "$out" ] && [ -x "$out/bin/rig-runtime" ]; then
  exec "$out/bin/rig-runtime"
fi
cd "$src"
mbx build --manifest-path runtime-rs/Cargo.toml -p rig-runtime
exec runtime-rs/target/debug/rig-runtime
```

`devenv.nix`:

```nix
{
  env.CRANE_RUNTIME_NIX = "${./runtime.nix}";
  env.CRANE_FLAKE = inputs.crane.outPath;
  env.NIXPKGS_FLAKE = inputs.nixpkgs.outPath;
  env.MBX_CACHE_DIR = "/var/cache/mbx";   # or the default ~/.cache/mbx

  processes.runtime = {
    ports.api.allocate = 7443;
    exec = ''
      export RIG_DATA_DIR="$DEVENV_STATE/rig/data"
      exec ${./run.sh} ${toString inputs.rig}
    '';
  };
}
```

## Why the check looks like that

`env.CRANE_RUNTIME = runtime.outPath;` in `devenv.nix` **forces the build**. The string carries a build context, so devenv realizes the derivation during evaluation — a 36 s build on every edit, which defeats the fallback. The store check has to happen at run time, from the `.outPath` value, which is context-free.

`nix eval … .outPath` costs about 1 s (flake evaluation plus a git dependency lookup) and builds nothing. `-x "$out/bin/rig-runtime"` then answers "is this content already built?".

## Large tracked checkouts

Everything above uses worktrunk for the worktrees. If the tracked checkout itself
is large, pot can create the worktrees with git-twig instead:

```toml
[stack]
worktree_backend = "twig"
```

Twig shares unchanged tracked files through CoW. worktrunk still checks, reports,
and removes the worktrees, so `pot status` and `pot clean` do not change. On a
12 MB checkout twig is slower to create than worktrunk; it pays off on repositories
where the checkout is hundreds of megabytes or more.

## Requirements and limits

- The crane hit only exists for content that has been built with the same derivation. Prime it with `pot ci` or a `pot warm` step at the base commit; otherwise every thread falls through to mbx.
- The crane binary is a release build; the mbx fallback is whatever Cargo's dev profile produces. Both run, but they are not byte-identical.
- First edit per thread is ~27 s. A background `mbx build` at start-up can hide that, but in the test it had not finished after 35 s and competed with the running stack; it is off by default (`MBX_WARM=0`).
- `pot clean` should call `mbx gc` (or `mbx clean` for the workspace), or the mbx cache keeps the removed checkout's target until the next collection.
- mbx needs a pinned binary. It is not in nixpkgs at the time of writing; the release tarball (MIT) works. Avoid `mbx setup`, which writes `~/.cargo`; call `mbx build` directly.
