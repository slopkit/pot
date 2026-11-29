# Patched git-twig 0.6.0

This is git-twig 0.6.0 from crates.io (https://github.com/leostera/git-twig),
unchanged except for one line in `src/sharing.rs`: the FICLONERANGE/dedupe
`ioctl` request is passed as `REQUEST as _`. Upstream declares it `c_ulong`,
which is glibc's `ioctl` signature; musl's takes `c_int`, so 0.6.0 does not
compile for the static musl build pot releases.

pot's `Cargo.toml` points `[patch.crates-io] git-twig` here. Remove this
directory and the patch entry once a fixed git-twig release is out.
