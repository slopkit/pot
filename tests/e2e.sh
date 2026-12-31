#!/usr/bin/env bash
# Real end-to-end test: two throwaway git repos, real `git`, real `devenv`.
#
# Not part of `cargo test`. Run from anywhere:
#
#     bash tests/e2e.sh
#     E2E_DIR=/tmp/my-run E2E_TIMEOUT=600 bash tests/e2e.sh
#     E2E_BACKEND=twig bash tests/e2e.sh     # worktrees through `pot __twig`
#
# E2E_BACKEND is the manifest's `worktree_backend`: `git` (default) or `twig`.
# Run it once per backend before a release.
#
# The stack root is removed on success and kept for inspection on failure.
# Any Rust change must be driven by `cargo test`; this script only proves the
# binary against the real subprocess boundaries.

set -uo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
E2E_DIR="${E2E_DIR:-/tmp/pot-e2e}"
E2E_TIMEOUT="${E2E_TIMEOUT:-600}"
E2E_BACKEND="${E2E_BACKEND:-git}"
POT_BIN="$REPO_ROOT/target/debug/pot"
# The stack repo's primary checkout and the default threads_dir beside it.
STACK="$E2E_DIR/stack"
THREADS="$E2E_DIR/stack.threads"
T="$THREADS/e2e"
T2="$THREADS/e2f"
UP_LOG="$E2E_DIR/pot-up.log"
UP_PID=""
UP2_PID=""
STOPPED=0

# Keep the run hermetic: no inherited executable overrides.
unset POT_GIT POT_TWIG POT_DEVENV POT_ROOT
# Test runs never send telemetry.
export DO_NOT_TRACK=1

missing=()
for tool in git devenv curl; do
  command -v "$tool" >/dev/null 2>&1 || missing+=("$tool")
done
if [ "${#missing[@]}" -gt 0 ]; then
  echo "skip: missing from PATH: ${missing[*]}"
  exit 0
fi

# One `ok:` line per assertion.
ok() { printf 'ok: %s\n' "$*"; }

show_cmd() {
  local out="" arg
  for arg in "$@"; do
    out+="$(printf '%q' "$arg") "
  done
  printf '%s' "${out% }"
}

# The failing command and its output, then out.
die() {
  printf 'FAIL: %s\n' "$*" >&2
  if [ -s "$UP_LOG" ]; then
    printf -- '--- %s (tail) ---\n' "$UP_LOG" >&2
    tail -n 40 "$UP_LOG" >&2
  fi
  exit 1
}

# Run a command that must succeed; capture its combined output in LAST_OUT.
LAST_OUT=""
run() {
  local desc="$1" status
  shift
  LAST_OUT="$("$@" 2>&1)"
  status=$?
  if [ "$status" -ne 0 ]; then
    printf 'FAIL: %s\ncommand: %s\nexit: %s\noutput:\n%s\n' \
      "$desc" "$(show_cmd "$@")" "$status" "$LAST_OUT" >&2
    exit 1
  fi
  ok "$desc"
}

# Run a command that must fail with a given exit status; capture output.
run_fails() {
  local desc="$1" want="$2" status
  shift 2
  LAST_OUT="$("$@" 2>&1)"
  status=$?
  if [ "$status" -ne "$want" ]; then
    printf 'FAIL: %s\ncommand: %s\nexit: %s (wanted %s)\noutput:\n%s\n' \
      "$desc" "$(show_cmd "$@")" "$status" "$want" "$LAST_OUT" >&2
    exit 1
  fi
  ok "$desc"
}

assert_contains() {
  local what="$1" haystack="$2" needle="$3"
  case "$haystack" in
    *"$needle"*) ok "$what" ;;
    *) die "$what: missing '$needle' in output: $haystack" ;;
  esac
}

# Stop a thread root's process manager, if it has one.
stop_thread() {
  [ -d "$1/.pot" ] || return 0
  (cd "$1/.pot" &&
    devenv --from "path:$1/profiles/chat" down >/dev/null 2>&1) || true
}

cleanup() {
  local status=$?
  trap - EXIT

  if [ -n "$UP_PID" ] && kill -0 "$UP_PID" 2>/dev/null; then
    kill "$UP_PID" 2>/dev/null || true
    wait "$UP_PID" 2>/dev/null || true
  fi
  if [ -n "$UP2_PID" ] && kill -0 "$UP2_PID" 2>/dev/null; then
    kill "$UP2_PID" 2>/dev/null || true
    wait "$UP2_PID" 2>/dev/null || true
  fi
  if [ "$STOPPED" -eq 0 ]; then
    stop_thread "$T"
    stop_thread "$T2"
  fi

  if [ "$status" -eq 0 ]; then
    rm -rf "$E2E_DIR"
    printf 'ok: removed %s\n' "$E2E_DIR"
  else
    printf 'kept %s for inspection\n' "$E2E_DIR" >&2
  fi
  exit "$status"
}
trap cleanup EXIT

process_port() { # process_port <thread root> <process>
  (cd "$1/.pot" &&
    devenv --from "path:$1/profiles/chat" processes list 2>/dev/null) |
    awk -v name="$2" '
      $1 == name {
        for (i = 1; i <= NF; i++) {
          if ($i ~ /^http:[0-9]+$/) {
            sub(/^http:/, "", $i)
            print $i
            exit
          }
        }
      }
    '
}

http_ok() {
  curl -fsS --max-time 3 -o /dev/null "http://127.0.0.1:$1/" >/dev/null 2>&1
}

up_alive() {
  local stat
  stat="$(ps -o stat= -p "$UP_PID" 2>/dev/null | tr -d ' ')"
  [ -n "$stat" ] && [ "${stat#Z}" = "$stat" ]
}

# Write a repo's devenv.nix. @REPO@ and @WEB@ stand in for the repo name so
# the Nix interpolation below stays literal in this shell heredoc.
write_repo_devenv() {
  cat >"$1/devenv.nix" <<'NIX'
{ pkgs, config, ... }:
{
  packages = [ pkgs.python3 ];

  processes.@WEB@ = {
    exec = ''
      echo "POT-E2E-MARKER-@REPO@-canonical"
      exec python -m http.server ${toString config.processes.@WEB@.ports.http.value}
    '';
    ports.http.allocate = 8080;
  };
}
NIX
  sed -i "s/@WEB@/${2}web/g; s/@REPO@/${2}/g" "$1/devenv.nix"
}

make_repo() {
  local name="$1" dir="$E2E_DIR/src/$1"
  mkdir -p "$dir"
  git -C "$dir" init -q -b main
  git -C "$dir" config user.email e2e@example.invalid
  git -C "$dir" config user.name "pot e2e"
  write_repo_devenv "$dir" "$name"
  git -C "$dir" add devenv.nix
  git -C "$dir" commit -qm "init $name"
  git -C "$dir" rev-parse --verify --quiet main >/dev/null ||
    die "repo $name has no commit on main"
}

# --- build -----------------------------------------------------------------

echo "build: RUSTUP_TOOLCHAIN=1.101.0 cargo build"
if ! build_out="$(cd "$REPO_ROOT" && RUSTUP_TOOLCHAIN=1.101.0 cargo build 2>&1)"; then
  printf 'FAIL: cargo build\n%s\n' "$build_out" >&2
  exit 1
fi
[ -x "$POT_BIN" ] || die "cargo build did not produce $POT_BIN"
ok "built target/debug/pot"

# --- throwaway root --------------------------------------------------------

# Stop anything a previous interrupted run left behind before deleting it.
stop_thread "$T"
stop_thread "$T2"
rm -rf "$E2E_DIR"
mkdir -p "$E2E_DIR/src" "$STACK/profiles/chat"

make_repo a
make_repo b

# The first `pot up` must create the canonical clone it cannot find.
rm -rf "$STACK/repos/b"

cat >"$STACK/pot.toml" <<EOF
[stack]
default_branch = "main"
worktree_backend = "$E2E_BACKEND"
# Keep thread roots in the throwaway dir, not the real XDG data dir.
threads_dir = "../stack.threads"

[repos.a]
url = "file://$E2E_DIR/src/a"
clone = "repos/a"

[repos.b]
url = "file://$E2E_DIR/src/b"
clone = "repos/b"

[profiles.chat]
repos = ["a", "b"]
devenv_dir = "profiles/chat"
EOF

cat >"$STACK/profiles/chat/devenv.yaml" <<'YAML'
inputs:
  nixpkgs:
    url: github:cachix/devenv-nixpkgs/rolling
  a:
    url: path:../../repos/a
    flake: false
  b:
    url: path:../../repos/b
    flake: false
imports: [a, b]
YAML

cat >"$STACK/profiles/chat/devenv.nix" <<'NIX'
{ ... }:
{
}
NIX

# The stack is a git repo, so each thread gets its own checkout of it.
printf '/repos/\n/.pot/\n' >"$STACK/.gitignore"
git -C "$STACK" init -q -b main
git -C "$STACK" config user.email e2e@example.invalid
git -C "$STACK" config user.name "pot e2e"
git -C "$STACK" add .gitignore pot.toml profiles
git -C "$STACK" commit -qm "stack"

ok "created stack repo $STACK (worktree_backend = $E2E_BACKEND)"

# `pot up` execs devenv, which needs a terminal for its TUI but not for a
# plain foreground run; the log file below is not a TTY, so switch it off.
export DEVENV_TUI=false

# --- materialize the thread ------------------------------------------------

# Create the worktrees with a stubbed devenv so the marker can be changed in
# the thread before any process starts.
run "pot up materialized the thread (devenv stub)" \
  env POT_ROOT="$STACK" POT_DEVENV=true "$POT_BIN" up chat --thread e2e

assert_contains "up logged the missing clone" "$LAST_OUT" "repo b: cloning"
[ -d "$STACK/repos/b/.git" ] || die "pot up did not clone repos/b"
ok "pot up cloned the missing canonical repo"

[ -f "$T/pot.toml" ] || die "pot up --thread e2e made no checkout at $T"
ok "the thread has its own checkout of the stack"
[ ! -e "$STACK/threads" ] || die "pot up wrote threads/ into the primary checkout"
[ -d "$T/repos/a" ] || die "missing $T/repos/a"
ok "repos/a exists"
[ -d "$T/repos/b" ] || die "missing $T/repos/b"
ok "repos/b exists"

# The marker in the thread differs from the one committed on main, so a log
# hit proves the process was evaluated from the thread worktree.
marker="POT-E2E-MARKER-a-e2e"
sed -i "s/POT-E2E-MARKER-a-canonical/$marker/" "$T/repos/a/devenv.nix"
grep -q "$marker" "$T/repos/a/devenv.nix" ||
  die "could not write $marker into repos/a/devenv.nix"
! grep -q "$marker" "$STACK/repos/a/devenv.nix" ||
  die "$marker leaked into the canonical clone"

# --- start the real stack --------------------------------------------------

(
  exec env POT_ROOT="$STACK" "$POT_BIN" up chat --thread e2e
) >>"$UP_LOG" 2>&1 &
UP_PID=$!

port_a=""
port_b=""
ready=0
deadline=$((SECONDS + E2E_TIMEOUT))
while [ "$SECONDS" -lt "$deadline" ]; do
  if ! up_alive; then
    wait "$UP_PID" 2>/dev/null
    status=$?
    UP_PID=""
    die "pot up exited before the stack served (exit $status)"
  fi
  port_a="$(process_port "$T" aweb)"
  port_b="$(process_port "$T" bweb)"
  if [ -n "$port_a" ] && [ -n "$port_b" ] && [ "$port_a" != "$port_b" ] &&
    http_ok "$port_a" && http_ok "$port_b"; then
    ready=1
    break
  fi
  sleep 2
done
[ "$ready" -eq 1 ] ||
  die "timed out after ${E2E_TIMEOUT}s waiting for aweb and bweb to answer HTTP (aweb=${port_a:-?} bweb=${port_b:-?})"

ok "aweb serves HTTP on :$port_a"
ok "bweb serves HTTP on :$port_b"

# The status table is derived from the same real git state.
run "pot status e2e lists both repos" \
  env POT_ROOT="$STACK" "$POT_BIN" status e2e
status_out="$LAST_OUT"

row_a="$(printf '%s\n' "$status_out" | awk '$2 == "a"')"
row_b="$(printf '%s\n' "$status_out" | awk '$2 == "b"')"
[ -n "$row_a" ] || die "pot status e2e has no row for a: $status_out"
[ -n "$row_b" ] || die "pot status e2e has no row for b: $status_out"
assert_contains "status row a is on stack/e2e" "$row_a" "stack/e2e"
assert_contains "status row b is on stack/e2e" "$row_b" "stack/e2e"
assert_contains "status row a points at the thread worktree" "$row_a" \
  "$T/repos/a"
assert_contains "status row b points at the thread worktree" "$row_b" \
  "$T/repos/b"

run "devenv process log contains the thread marker" \
  bash -c 'cd "$1/.pot" &&
    devenv --from "path:$1/profiles/chat" processes logs aweb -n 200 2>&1 | grep -F "$2"' \
  _ "$T" "$marker"
assert_contains "process log marker came from the thread worktree" "$LAST_OUT" "$marker"

# --- a second thread, running at the same time ----------------------------

(
  exec env POT_ROOT="$STACK" "$POT_BIN" up chat --thread e2f
) >>"$UP_LOG.e2f" 2>&1 &
UP2_PID=$!

port2_a=""
port2_b=""
ready=0
deadline=$((SECONDS + E2E_TIMEOUT))
while [ "$SECONDS" -lt "$deadline" ]; do
  if ! kill -0 "$UP2_PID" 2>/dev/null; then
    tail -n 40 "$UP_LOG.e2f" >&2
    die "pot up --thread e2f exited before its stack served"
  fi
  port2_a="$(process_port "$T2" aweb)"
  port2_b="$(process_port "$T2" bweb)"
  if [ -n "$port2_a" ] && [ -n "$port2_b" ] &&
    http_ok "$port2_a" && http_ok "$port2_b"; then
    ready=1
    break
  fi
  sleep 2
done
[ "$ready" -eq 1 ] ||
  die "timed out waiting for thread e2f (aweb=${port2_a:-?} bweb=${port2_b:-?})"
ok "thread e2f serves on :$port2_a and :$port2_b"

case " $port_a $port_b " in
  *" $port2_a "* | *" $port2_b "*)
    die "thread e2f reused a port of thread e2e ($port_a $port_b / $port2_a $port2_b)" ;;
esac
http_ok "$port_a" && http_ok "$port_b" || die "thread e2e stopped serving when e2f started"
ok "both threads serve at once on separate ports"
[ "$(git -C "$T2" rev-parse --abbrev-ref HEAD)" = "stack/e2f" ] ||
  die "$T2 is not on stack/e2f"
ok "thread e2f has its own checkout on stack/e2f"

run "pot down stopped thread e2f" \
  env POT_ROOT="$STACK" "$POT_BIN" down chat --thread e2f
for _ in $(seq 1 30); do
  kill -0 "$UP2_PID" 2>/dev/null || break
  sleep 1
done
wait "$UP2_PID" 2>/dev/null
UP2_PID=""
http_ok "$port_a" || die "stopping e2f stopped e2e"
ok "thread e2e still serves after e2f stopped"

run "pot clean e2f removed the second thread" \
  env POT_ROOT="$STACK" "$POT_BIN" clean e2f
[ ! -e "$T2" ] || die "$T2 still exists"
[ -z "$(git -C "$STACK" branch --list stack/e2f)" ] ||
  die "the stack repo kept the merged branch stack/e2f"
ok "the e2f checkout and its stack branch are gone"

# --- stop ------------------------------------------------------------------

run "pot down stopped the stack" \
  env POT_ROOT="$STACK" "$POT_BIN" down chat --thread e2e
STOPPED=1

if [ -n "$UP_PID" ]; then
  for _ in $(seq 1 30); do
    up_alive || break
    sleep 1
  done
  wait "$UP_PID" 2>/dev/null
  UP_PID=""
fi

if http_ok "$port_a" || http_ok "$port_b"; then
  die "the stack still answers on :$port_a/:$port_b after pot down"
fi
ok "down kept the worktrees and stopped serving"
[ -d "$T/repos/a" ] || die "pot down removed repos/a"

# --- pull ------------------------------------------------------------------

# The canonical clones carry no git identity of their own; the commits below
# land in thread worktrees and in the local origins.
export GIT_AUTHOR_NAME="pot e2e" GIT_AUTHOR_EMAIL=e2e@example.invalid
export GIT_COMMITTER_NAME="pot e2e" GIT_COMMITTER_EMAIL=e2e@example.invalid

# Advance one origin: the pull has upstream work to pick up.
advance_origin() { # advance_origin <repo> <marker> <message>
  printf '%s\n' "$2" >>"$E2E_DIR/src/$1/upstream.txt"
  git -C "$E2E_DIR/src/$1" add upstream.txt
  git -C "$E2E_DIR/src/$1" commit -qm "$3"
}

# The sed edit is the thread's own work. Commit it so the preflight is clean,
# and so the commit proves the replay keeps thread commits.
run "committed the thread's devenv.nix edit on stack/e2e" \
  git -C "$T/repos/a" commit -qam "thread marker"

advance_origin a "advance a" "advance origin a"
advance_origin b "advance b" "advance origin b"

run "pot pull chat moved both pins and replayed the thread" \
  env POT_ROOT="$STACK" "$POT_BIN" pull chat
pull_out="$LAST_OUT"
assert_contains "pull fetched repo a" "$pull_out" "repo a: fetching origin main"
assert_contains "pull replayed repo a" "$pull_out" "thread e2e repo a"
assert_contains "pull replayed repo b" "$pull_out" "thread e2e repo b"
assert_contains "pull summarized the pins" "$pull_out" "2 pins updated, 0 already current, 1 threads replayed"

for repo in a b; do
  [ "$(git -C "$STACK/repos/$repo" rev-parse main)" = \
    "$(git -C "$E2E_DIR/src/$repo" rev-parse main)" ] ||
    die "repos/$repo main did not reach its origin"
  ok "repos/$repo main equals origin/$repo main"
done

thread_log="$(git -C "$T/repos/a" log --format=%s stack/e2e)"
assert_contains "the replayed thread keeps the upstream commit" "$thread_log" "advance origin a"
assert_contains "the replayed thread keeps its own commit" "$thread_log" "thread marker"
[ "$(git -C "$T/repos/a" rev-list --count stack/e2e..main)" = "0" ] ||
  die "stack/e2e is behind main after the pull"
ok "stack/e2e is behind main by 0 commits"

run "pot status reports the pulled thread clean" \
  env POT_ROOT="$STACK" "$POT_BIN" status e2e
row_a="$(printf '%s\n' "$LAST_OUT" | awk '$2 == "a"')"
assert_contains "status row a is clean after the pull" "$row_a" " clean "

# --- pull one repo ---------------------------------------------------------

advance_origin a "advance a again" "advance origin a again"
b_before="$(git -C "$STACK/repos/b" rev-parse main)"

run "pot pull chat a moved only repo a" \
  env POT_ROOT="$STACK" "$POT_BIN" pull chat a
pull_out="$LAST_OUT"
assert_contains "the one-repo pull fetched a" "$pull_out" "repo a: fetching origin main"
case "$pull_out" in
  *"repo b: fetching"*) die "pot pull chat a fetched repo b: $pull_out" ;;
esac
ok "pot pull chat a left repo b alone"
[ "$(git -C "$STACK/repos/a" rev-parse main)" = \
  "$(git -C "$E2E_DIR/src/a" rev-parse main)" ] ||
  die "repos/a main did not reach its origin"
[ "$(git -C "$STACK/repos/b" rev-parse main)" = "$b_before" ] ||
  die "repos/b main moved on a one-repo pull"
ok "only repo a moved"

# --- a rebase conflict -----------------------------------------------------

sed -i "s/POT-E2E-MARKER-a-canonical/POT-E2E-MARKER-a-upstream/" \
  "$E2E_DIR/src/a/devenv.nix"
git -C "$E2E_DIR/src/a" commit -qam "conflict with the thread marker"

run_fails "pot pull named a conflicting rebase" 1 \
  env POT_ROOT="$STACK" "$POT_BIN" pull chat a
assert_contains "the conflict names repo a" "$LAST_OUT" "repo a"
assert_contains "the conflict explains how to continue" "$LAST_OUT" "rebase --continue"

# A linked worktree keeps its rebase state in the main clone's
# .git/worktrees/<name>, so ask git for the path rather than assuming it.
rebase_dir="$(git -C "$T/repos/a" rev-parse --git-path rebase-merge)"
case "$rebase_dir" in
  /*) ;;
  *) rebase_dir="$T/repos/a/$rebase_dir" ;;
esac
[ -d "$rebase_dir" ] || die "the conflicted worktree is not mid-rebase ($rebase_dir)"
ok "the conflicted worktree is mid-rebase"

run "git rebase --abort restored the worktree" \
  git -C "$T/repos/a" rebase --abort
[ ! -d "$rebase_dir" ] || die "the abort left the rebase in progress"
ok "rebase --abort left a clean worktree"

# Undo the conflicting upstream change, so the thread's marker commit applies
# cleanly on the retry; the throwaway stack does not need the conflict kept.
run "reverted the conflicting upstream change" \
  git -C "$E2E_DIR/src/a" revert --no-edit HEAD

# --- dirty state -----------------------------------------------------------

# A dirty unselected worktree does not block: b is dirty, a is selected.
echo dirty >"$T/repos/b/untracked.txt"
advance_origin a "advance a past the conflict" "advance origin a past the conflict"
run "a dirty repo b does not block pot pull chat a" \
  env POT_ROOT="$STACK" "$POT_BIN" pull chat a

# A dirty selected worktree stops the run before the canonical ref moves.
echo dirty >"$T/repos/a/untracked.txt"
advance_origin a "advance a again after the conflict" "advance origin a after the conflict"
a_before="$(git -C "$STACK/repos/a" rev-parse main)"
run_fails "pot pull refused the dirty a worktree" 1 \
  env POT_ROOT="$STACK" "$POT_BIN" pull chat a
assert_contains "the refusal names repo a" "$LAST_OUT" "dirty worktrees in selected repos: a"
[ "$(git -C "$STACK/repos/a" rev-parse main)" = "$a_before" ] ||
  die "a dirty worktree let the canonical a ref move"
ok "the dirty refusal left the canonical a ref where it was"
rm -f "$T/repos/a/untracked.txt"

# --- dry run ---------------------------------------------------------------

advance_origin a "advance a for the dry run" "advance origin a for the dry run"
a_before="$(git -C "$STACK/repos/a" rev-parse main)"
thread_before="$(git -C "$T/repos/a" rev-parse stack/e2e)"

run "pot pull chat a --dry-run printed the commands" \
  env POT_ROOT="$STACK" "$POT_BIN" pull chat a --dry-run
assert_contains "the dry run printed the fetch" "$LAST_OUT" "fetch origin main"
assert_contains "the dry run printed the rebase" "$LAST_OUT" "rebase main"
[ "$(git -C "$STACK/repos/a" rev-parse main)" = "$a_before" ] ||
  die "the dry run moved the canonical a ref"
[ "$(git -C "$T/repos/a" rev-parse stack/e2e)" = "$thread_before" ] ||
  die "the dry run moved the thread branch"
ok "the dry run moved no ref"

# --- clean -----------------------------------------------------------------

echo dirty >"$T/repos/a/untracked.txt"

run_fails "pot clean e2e refused a dirty thread" 1 \
  env POT_ROOT="$STACK" "$POT_BIN" clean e2e
assert_contains "clean refusal names repo a" "$LAST_OUT" "dirty worktrees: a"
[ -d "$T/repos/a" ] || die "pot clean removed a dirty worktree"
ok "clean refusal left repos/a in place"

run "pot clean e2e --force removed the thread" \
  env POT_ROOT="$STACK" "$POT_BIN" clean e2e --force

[ ! -e "$T" ] || die "$T still exists"
ok "the thread root is gone"
[ -z "$(git -C "$STACK" branch --list stack/e2e)" ] ||
  die "the stack repo kept the merged branch stack/e2e"
ok "the stack repo has no stack/e2e branch"

for repo in a b; do
  branches="$(git -C "$STACK/repos/$repo" branch --list 'stack/e2e')"
  [ -z "$branches" ] || die "repos/$repo still has branch stack/e2e: $branches"
  ok "repos/$repo has no stack/e2e branch"
done

printf 'e2e: all assertions passed\n'
