# pot

[![AI:X, written by AI](https://img.shields.io/badge/AI-EXECUTE-grey?style=flat&logoSize=auto&labelColor=13171f)](https://wito.dev/blog/my-ai-philosophy)

pot gives each task its own branch, git worktrees and devenv environment across every repository in a stack.

[![pot: one task, every repo](https://pot.slopkit.dev/og-image.png)](https://pot.slopkit.dev/)

![pot new creates two threads of a three-repo stack; pot status lists their worktrees](assets/demo.gif)

A task is a thread: one branch in every repo, in its own checkout of the stack. Threads do not share a directory, ports, a process manager or `.devenv` state, so two tasks run side by side and an agent started in one thread sees only that thread.

## Install

Requires Linux x86_64 or WSL2, Git 2.38 or newer, and `curl`.

```console
$ curl -fsSL https://pot.slopkit.dev/install.sh | sh
$ pot --version
pot 0.7.0
```

The script installs the newest stable release to `~/.local/bin/pot`, a 6 MB download. `pot update` replaces it with a later release.

pot starts your stack with [devenv](https://devenv.sh) 2.4 or newer and uses the one on your `PATH`. On a host without one, the first `pot up` fetches the devenv that release was tested with, about 71 MB, once per pot version. pot checks the download against the release's signature and keeps it in `~/.local/share/slopkit/pot-devenv`. `pot fetch-devenv` does that ahead of time, and `POT_OFFLINE=1` forbids it.

## Run the demo stack

The demo stack is a Rust API, an Astro app and a React package, listed in one `pot.toml`:

```console
$ git clone https://gitlab.techtailors.net/slopkit/demos/stack.git
$ cd stack
$ pot up demo
```

The first run clones the three repositories, creates the worktrees, builds the API and starts both processes. Open `http://localhost:4321`, or the port devenv prints.

In a second terminal, start another thread of the same stack:

```console
$ pot up demo --thread second
```

devenv gives the second thread the next free ports. `pot status` prints one row per repository of every thread, and `pot down demo --thread second` stops it.

## Documentation

- [Run the three-repo demo](https://pot.slopkit.dev/start/): the walkthrough above, step by step.
- [docs/guide.md](docs/guide.md): the manifest, every command, requirements and building from source.
- [Threads on Pile](docs/guide.md#threads-on-pile): check out a Pile Thread in every repo, and see what it waits for before it lands.
- [docs/design.md](docs/design.md): invariants, subprocess calls and non-goals.
- [docs/comparison.md](docs/comparison.md): pot next to monorepos, Compose, microVMs and remote dev environments.
- [CHANGELOG.md](CHANGELOG.md)

## Telemetry

pot sends one anonymous event per command to [analytics.slopkit.dev](https://analytics.slopkit.dev). The first command that sends one prints a notice.

- Collected: an anonymous installation ID, the command name (`up`, `status`, ...), exit code, duration, pot version, OS and architecture, and whether it ran in CI.
- Never collected: arguments, paths, file contents, environment variables, tokens or secrets, or who you are.

Turn it off with `pot analytics off`, or set `DO_NOT_TRACK=1` or `SLOPKIT_ANALYTICS=off`. `pot analytics` prints the current setting, and `pot analytics on` turns it back on.

## Status

Pre-alpha. Expect breakage, and [open an issue](https://github.com/slopkit/pot/issues) when you hit it.

## License

[EUPL-1.2](LICENSE)
