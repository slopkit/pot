# Patched git-twig 0.6.0

This is git-twig 0.6.0 from crates.io (https://github.com/leostera/git-twig),
unchanged except for two places, both for the static musl build pot releases:

- `src/sharing.rs`: the FICLONERANGE/dedupe `ioctl` request is passed as
  `REQUEST as _`. Upstream declares it `c_ulong`, which is glibc's `ioctl`
  signature; musl's takes `c_int`, so 0.6.0 does not compile.
- `src/adopt.rs`: `rename_exclusive` makes the `renameat2` system call itself.
  The musl that comes with Rust, 1.2.5, has no function of that name, so 0.6.0
  does not link.

pot's `Cargo.toml` points `[patch.crates-io] git-twig` here. Remove this
directory and the patch entry once a git-twig release has both.
