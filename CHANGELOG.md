# Changelog

All notable changes to this project are documented here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Added `pot up <profile>`, which creates or reuses a worktree per repo for a thread and then runs devenv with one input override per worktree.
- Added `pot clone <profile> [--dry-run]`, and made `up` and `ci` create any missing `repos/<name>` checkout from the manifest before they need it.
- Added `pot doctor [--json]`, a read-only preflight that names the first missing layer and the command that fixes it, including missing canonical clones.
- Added `pot status [--json]`, `pot down`, `pot clean`, `pot ci`, and `pot ls` for thread state, teardown, verification, and discovery.
- Added progress on stderr: a spinner with the phase, repo, and elapsed time on a terminal, and one plain line per action through a pipe; `--quiet`, `POT_QUIET`, `POT_NO_TUI`, and `NO_COLOR` control it.
- Added `DEVENV_TUI=false` for the foreground devenv child when stdout is a pipe and `DEVENV_TUI` is unset, so CI logs carry no terminal control codes.
- Added a static musl build as `packages.static` and a cram release artifact that needs no host glibc or libgcc.

[Unreleased]: https://gitlab.techtailors.net/slopkit/pot/-/commits/main
