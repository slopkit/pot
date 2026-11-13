# Changelog

All notable changes to this project are documented here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

This is the project's first changelog. Entries under `Unreleased` cover the
CLI as it stands, including commands that shipped in `pot-v0.1.0`.

### Added

- `pot up <profile>` creates or reuses a worktree per repo for a thread and then runs devenv with one input override per worktree.
- `pot clone <profile> [--dry-run]` creates missing `repos/<name>` checkouts from the manifest URLs, and `up` and `ci` do the same before they need a repo.
- `pot doctor [--json]` is a read-only preflight that names the first missing layer and the command that fixes it, including missing canonical clones.
- `pot status [--json]`, `pot down`, `pot clean`, `pot ci`, and `pot ls` cover thread state, teardown, verification, and discovery.
- Progress on stderr: a phase line and a spinner for the running action on a terminal, and one plain line per action through a pipe; `--quiet`, `POT_QUIET`, `POT_NO_TUI`, and `NO_COLOR` control it.
- `DEVENV_TUI=false` for the foreground devenv child when stdout is a pipe and `DEVENV_TUI` is unset, so CI logs carry no terminal control codes.
- A static musl build as `packages.static` and a cram release artifact that needs no host glibc or libgcc.

[Unreleased]: https://gitlab.techtailors.net/slopkit/pot/-/commits/main
