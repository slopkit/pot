# pot Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development.
> Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** a Rust CLI that materializes a per-task stack workspace and hands it to devenv.

**Architecture:** three layers, each with one testable seam. `config` reads
`pot.toml` into resolved absolute paths. `plan` turns manifest + profile +
thread into pure data: worktree paths, branch, and the exact argv vectors for
worktrunk and devenv. `exec` runs those argv vectors. The CLI is a thin
shell over the three. No state file, no Nix evaluation, no git plumbing.

**Tech Stack:** Rust 2021/2024, clap (derive), serde, toml, serde_json,
anyhow. Tests: `assert_cmd` + fake `wt`/`devenv` scripts, `tempfile`.

**Spec:** `docs/superpowers/specs/2026-10-27-pot-stack-orchestrator.md`

## Global Constraints

- Subprocesses: `wt` default `wt` (override `POT_WT`), `devenv` default
  `devenv` (override `POT_DEVENV`), root default walk-up for `pot.toml`
  (override `POT_ROOT`).
- Thread default = profile name. Branch default = `stack/<thread>`.
- Worktree path = `<root>/threads/<thread>/<repo>`.
- `WORKTRUNK_CONFIG_PATH` must always point at `<root>/.pot/worktrunk.toml`
  and be exported to every `wt` call.
- Every `wt` call includes `--no-hooks` and `--yes` where supported.
- `pot ci` never passes `-o`.
- `pot clean` passes `--force` and `--force-delete` and `--yes` to
  `wt remove`.
- Exit codes: 2 for manifest/usage errors, 1 for subprocess failure.
- No new dependency beyond clap, serde, toml, serde_json, anyhow,
  assert_cmd, tempfile, predicates.

---

### Task 1: crate skeleton, manifest, profile resolution

**Files:** `Cargo.toml`, `rust-toolchain.toml`, `.gitignore`, `src/main.rs`,
`src/lib.rs`, `src/config.rs`, `src/cli.rs`, `tests/manifest.rs`,
`tests/fixtures/pot.toml`

**Interfaces produced (later tasks depend on these exact names):**

```rust
pub struct Manifest {
    pub root: PathBuf,
    pub stack: Stack,                  // Stack { default_branch: String }
    pub repos: BTreeMap<String, Repo>, // Repo { url: String, clone: PathBuf, base_ref: String }
    pub profiles: BTreeMap<String, Profile>, // Profile { repos: Vec<String>, devenv_dir: PathBuf }
}
impl Manifest {
    pub fn load(root: &Path) -> Result<Manifest>;
    pub fn discover(start: &Path) -> Result<Manifest>;   // walks up for pot.toml
    pub fn profile(&self, name: &str) -> Result<Resolved>;
}
pub struct Resolved {
    pub name: String,
    pub devenv_dir: PathBuf,            // absolute
    pub repos: Vec<ResolvedRepo>,       // profile order preserved
}
pub struct ResolvedRepo {
    pub name: String,
    pub clone: PathBuf,                 // absolute
    pub base_ref: String,
}
```

- [ ] Test: fixture parses; `clone` defaults to `repos/<name>`; `ref`
  defaults to `[stack].default_branch`; `devenv_dir` defaults to
  `profiles/<profile>`. Run `cargo test --test manifest`.
- [ ] Test: unknown profile error message contains `unknown profile 'x'` and
  the sorted known profile names; unknown repo in a profile does the same.
- [ ] Implement until green.
- [ ] `cli.rs`: clap derive with the five subcommands from the spec and no
  behaviour yet (each returns `todo!()`); `main.rs` dispatches, maps
  manifest errors to exit 2.
- [ ] Commit.

### Task 2: plan + argv assembly (pure)

**Files:** `src/plan.rs`, `src/argv.rs`, `tests/plan.rs`

**Interfaces produced:**

```rust
pub struct ThreadPlan {
    pub thread: String,
    pub branch: String,
    pub devenv_dir: PathBuf,
    pub worktrees: Vec<Worktree>,   // Worktree { repo: String, clone: PathBuf, path: PathBuf }
}
pub fn thread_plan(m: &Manifest, profile: &str, thread: Option<&str>,
                   branch: Option<&str>, base: Option<&str>) -> Result<ThreadPlan>;

pub fn switch_argv(wt: &str, root: &Path, w: &Worktree, branch: &str,
                   base: &str, create: bool) -> Vec<String>;
pub fn remove_argv(wt: &str, w: &Worktree, branch: &str) -> Vec<String>;
pub fn list_argv(wt: &str, clone: &Path, branches: bool) -> Vec<String>;
pub fn up_argv(devenv: &str, plan: &ThreadPlan) -> Vec<String>;
pub fn down_argv(devenv: &str) -> Vec<String>;
pub fn test_argv(devenv: &str) -> Vec<String>;
```

Exact expected strings (assert equality, not "contains"):

```
switch_argv("wt", "/r", {repo:"ui", clone:"/r/repos/ui", path:"/r/threads/t1/ui"},
            "stack/t1", "main", true) ==
["wt","-C","/r/repos/ui","--config-set",
 "worktree-path = \"/r/threads/t1/{{ repo }}\"",
 "switch","--create","stack/t1","--base","main",
 "--no-cd","--no-hooks","--yes","--format=json"]

remove_argv("wt", w, "stack/t1") ==
["wt","-C","/r/repos/ui","remove","stack/t1","--force","--force-delete","--yes"]

list_argv("wt", "/r/repos/ui", true) ==
["wt","-C","/r/repos/ui","list","--format=json","--branches"]

up_argv("devenv", plan) ==
["devenv","-o","rig","path:/r/threads/t1/rig","-o","ui","path:/r/threads/t1/ui","up"]

down_argv("devenv") == ["devenv","down"];  test_argv("devenv") == ["devenv","test"]
```

- [ ] Test `thread_plan` defaults: thread=profile, branch=`stack/<thread>`,
  paths `<root>/threads/<thread>/<repo>`, repo order preserved.
- [ ] Test `--thread` changes branch to `stack/<thread>` and paths.
- [ ] Test explicit `--branch` and `--base` win.
- [ ] Test every argv string above exactly.
- [ ] Implement; commit.

### Task 3: exec layer + `pot up` / `pot down`

**Files:** `src/exec.rs`, `src/up.rs`, `tests/up.rs`,
`tests/helpers/fake_bin.rs` or `tests/helpers/mod.rs`

**Interfaces produced:**

```rust
pub struct Cmd { pub argv: Vec<String>, pub env: Vec<(String,String)>, pub cwd: Option<PathBuf> }
pub trait Runner { fn run(&self, cmd: &Cmd) -> Result<Output>; }        // Output { status, stdout, stderr }
pub trait Exec { fn exec(&self, cmd: &Cmd) -> Result<()>; }             // replaces the process
```

Fake binaries (test helper writes them):

```sh
#!/bin/sh
printf '%s\n' "$@" >> "$ARGV_LOG"
cat "$FIXTURE_JSON"   # when set
exit "${FIXTURE_EXIT:-0}"
```

- [ ] Test: `pot up chat --dry-run` prints the five switch commands and the
  devenv command, runs nothing (no ARGV_LOG).
- [ ] Test: `pot up` calls `wt switch` per repo in profile order, then
  `devenv -o … up`; argv compared exactly; `WORKTRUNK_CONFIG_PATH` present in
  env of every wt call and absent from devenv.
- [ ] Test: branch already exists (`wt list --format=json --branches` fixture
  contains `stack/chat`) → switch argv has no `--create`.
- [ ] Test: `wt switch` exits nonzero but prints JSON → pot reports which
  repos were materialized and exits 1.
- [ ] Test: `pot down` runs `devenv down` in the profile dir.
- [ ] Implement; commit.

### Task 4: `pot status`

**Files:** `src/status.rs`, `tests/status.rs`, fixtures with real
`wt list --format=json` schema-2 payloads.

- [ ] Test: two repos, one dirty and ahead → table rows
  `ui  stack/chat  dirty  ↑1  /r/threads/chat/ui`.
- [ ] Test: `--json` emits `[{"repo":"ui","branch":"stack/chat","path":…,"modified":true,"untracked":false,"ahead":1,"behind":0}]`.
- [ ] Test: repo with no worktree in the thread is skipped, not an error.
- [ ] Test: malformed JSON from wt → exit 1 with a message naming the repo.
- [ ] Implement; commit.

### Task 5: `pot clean`, `pot ci`, `pot ls`

**Files:** `src/clean.rs`, `src/ci.rs`, `src/ls.rs`, `tests/clean.rs`,
`tests/ci.rs`

- [ ] Test: clean on a clean thread runs `wt remove` per repo with
  `--force --force-delete --yes`, then removes `threads/<thread>`.
- [ ] Test: clean refuses when any repo reports modified/untracked and
  `--force` is absent; exit 1, message names the repo.
- [ ] Test: clean `--dry-run` prints the removes and deletes nothing.
- [ ] Test: `pot ci chat` runs `devenv test` in the profile dir with no `-o`.
- [ ] Test: `pot ls` lists profiles and thread directories.
- [ ] Implement; commit.

### Task 6: packaging and real end-to-end

**Files:** `devenv.nix`, `devenv.yaml`, `flake.nix`, `.gitlab-ci.yml`,
`README.md`, `tests/e2e.sh`

- [ ] `devenv.nix`: `languages.rust.enable`, `rust-toolchain.toml` pin,
  `enterShell` running `cargo --version`.
- [ ] `flake.nix`: `crane` inputs, `packages.default = pot`, `devShells.default`
  matching devenv's toolchain.
- [ ] `.gitlab-ci.yml`: `nix` tag; stages `test` (`cargo test --locked` inside
  `nix develop`) and `build` (`nix build .#default`); no deploy.
- [ ] `tests/e2e.sh`: two throwaway repos with a `devenv.nix` exposing an
  HTTP process each; `pot up` in the background against real `wt` and
  `devenv`; assert both ports answer, `pot status` reports both, `pot clean`
  removes everything. Skips with exit 0 when `wt` or `devenv` is missing.
- [ ] Run: `cargo fmt --check`, `cargo clippy -- -D warnings`,
  `cargo test --locked`, `bash tests/e2e.sh`. All green.
- [ ] Commit.

## Self-review notes

- Spec section "Error handling" → Tasks 1, 3, 4.
- Spec section "Non-goals" → no task implements forge/Nix/daemon work; correct.
- `ResolvedRepo` carries `base_ref`; `thread_plan` uses it unless `--base`.
- `ls` needs the root only; it uses `Manifest::discover`.
