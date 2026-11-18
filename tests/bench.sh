#!/usr/bin/env bash
# Benchmark pot's per-thread cost against a real stack.
#
# Not part of `cargo test`. It measures wall time, memory, and disk for the
# stack named in a pot manifest, so the numbers can go into a blog post or a
# release note without hand-waving.
#
#   bash tests/bench.sh                 # disk-safe phases, local clones
#   bash tests/bench.sh --copy          # + seed a thread from a warm one
#   bash tests/bench.sh --full          # + real `pot up`, resume, residency
#   bash tests/bench.sh --base ~/Projects/stack-agency --samples 10
#
# Phases and what each number means:
#
#   observe   the base stack as it already exists: bytes per thread, and what
#             dominates them. Runs first, writes nothing.
#   plan      `pot up --dry-run`: manifest parse and argv assembly only.
#   clone     canonical clones from the manifest URLs, into an empty work dir.
#   worktree  clones present -> one worktree per repo + the thread project
#             directory, with devenv stubbed (`POT_DEVENV` exits 1). This is
#             the part pot itself owns: git, worktrunk, directory layout.
#             Also times `pot clean` and checks what it leaves behind.
#   manual    plain `git worktree add` per repo: the no-pot control.
#   copy      `wt step copy-ignored` from a warm thread in the base stack into
#             a temporary thread. Reports apparent bytes (du) and real bytes
#             (df delta), which differ by exactly the reflink saving.
#   up        real `pot up` to the first ready process and to all ready ports.
#             Dominated by devenv evaluation and the stack's own builds.
#   resume    `pot up` on an existing, stopped thread.
#   residency K threads started at once, with peak and steady PSS per thread,
#             stopping before the machine swaps.
#
# Disk-safe phases are observe/plan/clone/worktree/manual. `copy` writes a
# temporary thread into the base stack and removes it (reflinks, so ~no data).
# `up`, `resume`, and `residency` write a full thread's build output per task
# and are gated on free space; `--force-disk` overrides the gate.
#
# Output: a markdown table on stdout, raw samples in TSV, and JSON under the
# work dir. The work dir is removed on success and kept on failure.
#
# Overrides: POT_BIN (default: repo build, else `pot` on PATH), POT_WT
# (default: `wt` on PATH, else ~/.local/share/pot/wt/bin/wt), BENCH_BASE,
# BENCH_PROFILE, BENCH_WORK, BENCH_SAMPLES, BENCH_THREADS, BENCH_MIN_AVAIL_MB.

set -uo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

BASE="${BENCH_BASE:-$HOME/Projects/stack-agency}"
PROFILE="${BENCH_PROFILE:-agency}"
WORK="${BENCH_WORK:-${TMPDIR:-/tmp}/pot-bench}"
SAMPLES="${BENCH_SAMPLES:-5}"
THREADS="${BENCH_THREADS:-2}"
MIN_AVAIL_MB="${BENCH_MIN_AVAIL_MB:-2048}"
TIMEOUT_COLD="${BENCH_TIMEOUT_COLD:-900}"
TIMEOUT_WARM="${BENCH_TIMEOUT_WARM:-300}"
FULL=0
COPY=0
SEED=""
FORCE_DISK=0
KEEP=0
NETWORK=0
JSON_OUT=""

usage() { sed -n '2,44p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0; }

while [ $# -gt 0 ]; do
  case "$1" in
    --base) BASE="$2"; shift 2 ;;
    --profile) PROFILE="$2"; shift 2 ;;
    --work) WORK="$2"; shift 2 ;;
    --samples) SAMPLES="$2"; shift 2 ;;
    --threads) THREADS="$2"; shift 2 ;;
    --min-avail-mb) MIN_AVAIL_MB="$2"; shift 2 ;;
    --full) FULL=1; shift ;;
    --copy) COPY=1; shift ;;
    --seed) SEED="$2"; shift 2 ;;
    --force-disk) FORCE_DISK=1; shift ;;
    --keep) KEEP=1; shift ;;
    --network) NETWORK=1; shift ;;
    --json) JSON_OUT="$2"; shift 2 ;;
    -h|--help) usage ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

RAW=""
UP_PID=""
UP_PEAK=0
STARTED_THREADS=()
CLEANED_THREADS=()

# --- helpers ---------------------------------------------------------------

now_ms() { date +%s%3N; }
log() { printf '%s\n' "$*" >&2; }
die() { printf 'FAIL: %s\n' "$*" >&2; exit 1; }
emit() { printf '%s\t%s\t%s\t%s\t%s\n' "$1" "$2" "$3" "$4" "$5" >>"$RAW"; }

du_b() { [ -e "$1" ] || { printf 0; return; }; du -sb "$1" 2>/dev/null | cut -f1; }
du_h() { [ -e "$1" ] || { printf '0 B'; return; }; du -sh "$1" 2>/dev/null | cut -f1; }
avail_b() { df -B1 --output=avail "$1" | tail -1 | tr -d ' '; }
mem_kb() { awk -v k="$1" '/^[A-Za-z]+:/ { gsub(":", "", $1); if ($1 == k) print $2 }' /proc/meminfo; }

# Every descendant of a pid, one per line.
tree_pids() {
  printf '%s\n' "$1"
  local k
  for k in $(ps -o pid= --ppid "$1" 2>/dev/null | tr -d ' '); do
    tree_pids "$k"
  done
}

# PSS is the honest number for shared pages; RSS is the fallback.
tree_pss_kb() {
  tree_pids "$1" | while IFS= read -r pid; do
    [ -n "$pid" ] || continue
    if [ -r "/proc/$pid/smaps_rollup" ]; then
      awk '/^Pss:/ { print $2 }' "/proc/$pid/smaps_rollup" 2>/dev/null
    else
      ps -o rss= -p "$pid" 2>/dev/null | tr -d ' '
    fi
  done | awk '{ s += $1 } END { printf "%d", s }'
}

listed_ports() { # thread
  ( cd "$WORK/stack/.pot/threads/$1" 2>/dev/null &&
      devenv --from "path:$WORK/stack/profiles/$PROFILE" processes list 2>/dev/null ) |
    awk '{ for (i = 1; i <= NF; i++) if ($i ~ /^http:[0-9]+$/) { sub(/^http:/, "", $i); print $i } }' |
    sort -u
}

http_ok() { curl -fsS --max-time 2 -o /dev/null "http://127.0.0.1:$1/" >/dev/null 2>&1; }

pot() { "$POT_BIN" "$@"; }

fmt_ms() { awk -v ms="$1" 'BEGIN {
  if (ms < 1000) printf "%d ms", ms;
  else if (ms < 60000) printf "%.1f s", ms / 1000;
  else printf "%.1f min", ms / 60000 }'; }

fmt_b() { awk -v b="$1" 'BEGIN {
  split("B KiB MiB GiB TiB", u, " "); i = 1;
  while (b >= 1024 && i < 5) { b /= 1024; i++ }
  printf (i == 1 ? "%.0f %s" : "%.1f %s"), b, u[i] }'; }

# --- preflight -------------------------------------------------------------

[ -f "$BASE/pot.toml" ] || die "no $BASE/pot.toml (pass --base)"

POT_BIN="${POT_BIN:-}"
if [ -z "$POT_BIN" ]; then
  if [ -x "$REPO_ROOT/target/release/pot" ]; then POT_BIN="$REPO_ROOT/target/release/pot"
  elif [ -x "$REPO_ROOT/target/debug/pot" ]; then POT_BIN="$REPO_ROOT/target/debug/pot"
  else POT_BIN="$(type -P pot || true)"
  fi
fi
[ -n "$POT_BIN" ] && [ -x "$POT_BIN" ] || die "no pot binary (build it or set POT_BIN)"

if [ -z "${POT_WT:-}" ]; then
  if type -P wt >/dev/null 2>&1; then POT_WT="$(type -P wt)"
  elif [ -x "$HOME/.local/share/pot/wt/bin/wt" ]; then POT_WT="$HOME/.local/share/pot/wt/bin/wt"
  fi
fi
[ -n "${POT_WT:-}" ] && [ -x "$POT_WT" ] || die "no worktrunk binary (set POT_WT)"

for tool in devenv curl jq git du df ps; do
  command -v "$tool" >/dev/null 2>&1 || die "missing from PATH: $tool"
done

export POT_WT POT_QUIET=1 DEVENV_TUI=false
unset POT_DEVENV POT_ROOT

rm -rf "$WORK"
mkdir -p "$WORK/stack/profiles" "$WORK/logs"
RAW="$WORK/raw.tsv"
: >"$RAW"

cleanup() {
  local status=$? t
  trap - EXIT

  if [ -n "$UP_PID" ] && kill -0 "$UP_PID" 2>/dev/null; then
    kill "$UP_PID" 2>/dev/null || true
    wait "$UP_PID" 2>/dev/null || true
  fi
  for t in "${STARTED_THREADS[@]:-}"; do
    [ -d "$WORK/stack/.pot/threads/$t" ] || continue
    ( cd "$WORK/stack/.pot/threads/$t" &&
        devenv --from "path:$WORK/stack/profiles/$PROFILE" down >/dev/null 2>&1 ) || true
  done
  if [ -n "$BASE_THREAD" ]; then
    ( cd "$BASE" && pot down "$PROFILE" --thread "$BASE_THREAD" >/dev/null 2>&1 ) || true
    ( cd "$BASE" && pot clean "$BASE_THREAD" --force >/dev/null 2>&1 ) || true
  fi
  for t in "${STARTED_THREADS[@]:-}" "${CLEANED_THREADS[@]:-}"; do
    [ -n "$t" ] && [ -d "$WORK/stack" ] || continue
    ( cd "$WORK/stack" && pot clean "$t" --force >/dev/null 2>&1 ) || true
  done

  if [ "$status" -eq 0 ] && [ "$KEEP" -eq 0 ]; then
    rm -rf "$WORK"
  else
    printf 'kept %s for inspection\n' "$WORK" >&2
  fi
  exit "$status"
}
trap cleanup EXIT

# --- metadata --------------------------------------------------------------

{
  printf 'pot\t%s\n' "$("$POT_BIN" --version 2>&1 | head -1)"
  printf 'pot_path\t%s\n' "$POT_BIN"
  printf 'wt\t%s\n' "$("$POT_WT" --version 2>&1 | head -1)"
  printf 'devenv\t%s\n' "$(devenv --version 2>&1 | head -1)"
  printf 'nix\t%s\n' "$(nix --version 2>&1 | head -1)"
  printf 'host\t%s\n' "$(uname -srm)"
  printf 'cpu_count\t%s\n' "$(nproc)"
  printf 'mem_total_mb\t%s\n' "$(( $(mem_kb MemTotal) / 1024 ))"
  printf 'swap_total_mb\t%s\n' "$(( $(mem_kb SwapTotal) / 1024 ))"
  printf 'work_fs\t%s\n' "$(df -T "$WORK" | tail -1 | awk '{ print $2 }')"
  printf 'base\t%s\n' "$BASE"
  printf 'profile\t%s\n' "$PROFILE"
  printf 'samples\t%s\n' "$SAMPLES"
} >"$WORK/meta.tsv"

log "bench: $BASE ($PROFILE) -> $WORK"
log "bench: $("$POT_BIN" --version 2>&1 | head -1) | $("$POT_WT" --version 2>&1 | head -1) | $(devenv --version 2>&1 | head -1)"

# --- prepare: a stack copy, with local remotes by default ------------------

prepare_stack() {
  cp "$BASE/pot.toml" "$WORK/stack/pot.toml"
  rm -rf "$WORK/stack/profiles/$PROFILE"
  cp -r "$BASE/profiles/$PROFILE" "$WORK/stack/profiles/$PROFILE"

  [ "$NETWORK" -eq 1 ] && return 0

  # Rewrite gitlab URLs to the local canonical clones: same git work, no
  # network variance. Any repo without a local clone keeps its URL.
  local tmp="$WORK/pot.local.toml" line name="" last=""
  : >"$tmp"
  while IFS= read -r line; do
    case "$line" in
      \[repos.*\])
        last="${line#\[repos.}"; last="${last%\]}"
        printf '%s\n' "$line" >>"$tmp"
        ;;
      url\ =\ *)
        if [ -n "$last" ] && [ -d "$BASE/repos/$last" ]; then
          printf 'url = "file://%s"\n' "$BASE/repos/$last" >>"$tmp"
        else
          printf '%s\n' "$line" >>"$tmp"
        fi
        ;;
      *) printf '%s\n' "$line" >>"$tmp" ;;
    esac
  done <"$BASE/pot.toml"
  mv "$tmp" "$WORK/stack/pot.toml"
}

# The stack copy needs canonical clones before `plan` can call `wt list`.
warm_clones() {
  ( cd "$WORK/stack" && pot clone "$PROFILE" >"$WORK/logs/clone-warm.log" 2>&1 ) ||
    die "warm clone failed (see logs/clone-warm.log)"
}

# --- observe ---------------------------------------------------------------

phase_observe() {
  local t name bytes dir target node dev
  for t in "$BASE"/threads/*; do
    [ -d "$t" ] || continue
    name="$(basename "$t")"
    bytes="$(du_b "$t")"
    target=0; node=0
    while IFS= read -r dir; do target=$((target + $(du_b "$dir"))); done \
      < <(find "$t" -maxdepth 4 -type d -name target 2>/dev/null)
    while IFS= read -r dir; do node=$((node + $(du_b "$dir"))); done \
      < <(find "$t" -maxdepth 5 -type d -name node_modules 2>/dev/null)
    dev="$(du_b "$BASE/.pot/threads/$name")"
    emit observe "thread:$name" 0 "$bytes" \
      "cargo_target=$(fmt_b "$target") node_modules=$(fmt_b "$node") devenv=$(fmt_b "$dev")"
  done
  emit observe "canonical_repos" 0 "$(du_b "$BASE/repos")" "shared by every thread"
}

# --- plan ------------------------------------------------------------------

phase_plan() {
  local i t0 t1 rc
  for i in $(seq 1 "$SAMPLES"); do
    t0="$(now_ms)"
    ( cd "$WORK/stack" && pot up "$PROFILE" --dry-run >/dev/null 2>&1 ); rc=$?
    t1="$(now_ms)"
    [ "$rc" -eq 0 ] || die "dry-run failed (rc=$rc); see $WORK/logs"
    emit plan "sample$i" "$((t1 - t0))" 0 "no writes"
  done
}

# --- clone -----------------------------------------------------------------

phase_clone() {
  local i t0 t1 rc bytes
  for i in $(seq 1 "$SAMPLES"); do
    rm -rf "$WORK/stack/repos"
    t0="$(now_ms)"
    ( cd "$WORK/stack" && pot clone "$PROFILE" >"$WORK/logs/clone-$i.log" 2>&1 ); rc=$?
    t1="$(now_ms)"
    [ "$rc" -eq 0 ] || die "pot clone failed (rc=$rc)"
    bytes="$(du_b "$WORK/stack/repos")"
    emit clone "sample$i" "$((t1 - t0))" "$bytes" \
      "$([ "$NETWORK" -eq 1 ] && echo network || echo local)"
  done
}

# --- worktree: pot's own cost, devenv stubbed ------------------------------

phase_worktree() {
  local i t0 t1 rc thread n before after reclaim leftover repo
  for i in $(seq 1 "$SAMPLES"); do
    thread="bench-wt-$i"
    CLEANED_THREADS+=("$thread")

    t0="$(now_ms)"
    ( cd "$WORK/stack" && POT_DEVENV=/bin/false pot up "$PROFILE" --thread "$thread" \
        >"$WORK/logs/$thread.log" 2>&1 ); rc=$?
    t1="$(now_ms)"
    # devenv is stubbed, so exit 1 is expected; the worktrees must exist.
    [ "$rc" -eq 1 ] || die "stubbed up exited $rc, wanted 1 (see logs/$thread.log)"
    n="$(cd "$WORK/stack" && pot status "$thread" --json 2>/dev/null | jq 'length')"
    [ "${n:-0}" -ge 1 ] || die "stubbed up created no worktrees for $thread"
    emit worktree "sample$i" "$((t1 - t0))" "$(du_b "$WORK/stack/threads/$thread")" \
      "repos=$n devenv=stubbed"

    before="$(du_b "$WORK/stack")"
    t0="$(now_ms)"
    ( cd "$WORK/stack" && pot clean "$thread" --force >"$WORK/logs/clean-$i.log" 2>&1 ) ||
      die "clean $thread failed"
    t1="$(now_ms)"
    after="$(du_b "$WORK/stack")"
    reclaim=$((before - after))
    emit worktree-clean "sample$i" "$((t1 - t0))" "$reclaim" "before=$(fmt_b "$before") after=$(fmt_b "$after")"

    leftover=0
    [ -d "$WORK/stack/threads/$thread" ] && leftover=$((leftover + 1))
    [ -d "$WORK/stack/.pot/threads/$thread" ] && leftover=$((leftover + 1))
    for repo in "$WORK/stack"/repos/*; do
      [ -d "$repo" ] || continue
      git -C "$repo" worktree list 2>/dev/null | grep -q "threads/$thread/" && leftover=$((leftover + 1))
      [ -n "$(git -C "$repo" branch --list "stack/$thread" 2>/dev/null)" ] && leftover=$((leftover + 1))
    done
    emit clean-leftover "sample$i" 0 "$leftover" "dirs+worktrees+branches left"
  done
}

# --- manual control: plain git, same work, no pot --------------------------
# The baseline the steelman asks for: what does a hand-written script cost for
# the same three worktrees and branches?

phase_manual() {
  local i t0 t1 thread repo
  for i in $(seq 1 "$SAMPLES"); do
    thread="bench-manual-$i"
    t0="$(now_ms)"
    for repo in "$WORK/stack"/repos/*; do
      [ -d "$repo" ] || continue
      git -C "$repo" worktree add -q -b "stack/$thread" \
        "$WORK/stack/threads/$thread/$(basename "$repo")" HEAD >/dev/null 2>&1 || true
    done
    t1="$(now_ms)"
    local made
    made="$(find "$WORK/stack/threads/$thread" -maxdepth 1 -mindepth 1 -type d 2>/dev/null | wc -l)"
    [ "$made" -ge 1 ] || die "manual worktree control created nothing"
    emit worktree-manual "sample$i" "$((t1 - t0))" "$(du_b "$WORK/stack/threads/$thread")" \
      "git worktree add x$(ls "$WORK/stack/repos" | wc -l), no project dir"
    for repo in "$WORK/stack"/repos/*; do
      [ -d "$repo" ] || continue
      git -C "$repo" worktree remove --force \
        "$WORK/stack/threads/$thread/$(basename "$repo")" >/dev/null 2>&1 || true
      git -C "$repo" branch -D "stack/$thread" >/dev/null 2>&1 || true
    done
    rm -rf "$WORK/stack/threads/$thread"
  done
}

# --- copy: seed a thread from an existing warm thread ----------------------
# Runs against the base stack, because that is where a warm worktree lives.
# It creates one temporary thread with devenv stubbed, copies each repo's
# gitignored files into it, measures time and disk, then removes it.

phase_copy() {
  local seed repo from before avail_a avail_b t0 t1 apparent real
  seed="${SEED:-}"
  if [ -z "$seed" ]; then
    seed="$(ls -1dt "$BASE"/threads/*/ 2>/dev/null | head -1 | xargs -r basename)"
  fi
  if [ -z "$seed" ] || [ ! -d "$BASE/threads/$seed" ]; then
    log "skip: copy (no thread in $BASE to seed from; pass --seed)"
    return 0
  fi
  log "copy: seed thread $seed in $BASE"

  BASE_THREAD="bench-copy"
  ( cd "$BASE" && env POT_DEVENV=/bin/false "$POT_BIN" up "$PROFILE"       --thread "$BASE_THREAD" >"$WORK/logs/base-copy-up.log" 2>&1 ) || true
  [ -d "$BASE/threads/$BASE_THREAD" ] || die "copy phase could not create a thread in $BASE"

  for repo in $(ls "$BASE/threads/$BASE_THREAD"); do
    from="$( cd "$BASE" && "$POT_WT" -C "repos/$repo" list --format=json 2>/dev/null |
      jq -r --arg p "$BASE/threads/$seed/$repo" '
        .items[] | select((.worktree.path // .path) == $p) | .branch' | head -1 )"
    if [ -z "$from" ] || [ "$from" = "null" ]; then
      log "copy: repo $repo has no worktree for thread $seed, skipping"
      continue
    fi
    before="$(du_b "$BASE/threads/$BASE_THREAD/$repo")"
    avail_a="$(avail_b "$BASE")"
    t0="$(now_ms)"
    ( cd "$BASE" && "$POT_WT" -C "repos/$repo" step copy-ignored         --from "$from" --to "stack/$BASE_THREAD" >"$WORK/logs/copy-$repo.log" 2>&1 ) ||
      log "copy: repo $repo failed (see logs/copy-$repo.log)"
    t1="$(now_ms)"
    apparent="$(du_b "$BASE/threads/$BASE_THREAD/$repo")"
    avail_b="$(avail_b "$BASE")"
    real=$((avail_a - avail_b))
    emit copy "$repo" "$((t1 - t0))" "$((apparent - before))" \
      "from=$from real_bytes=$real"
  done

  ( cd "$BASE" && pot clean "$BASE_THREAD" --force >/dev/null 2>&1 ) || true
  BASE_THREAD=""
}

# --- real threads ----------------------------------------------------------

start_thread() { # thread timeout_s label
  local thread="$1" timeout="$2" label="$3"
  local t0 first all p ports ready pss peak avail elapsed
  t0="$(now_ms)"; first=0; all=0; peak=0
  ( cd "$WORK/stack" && pot up "$PROFILE" --thread "$thread" ) >"$WORK/logs/$thread.log" 2>&1 &
  UP_PID=$!
  STARTED_THREADS+=("$thread")

  while kill -0 "$UP_PID" 2>/dev/null; do
    pss="$(tree_pss_kb "$UP_PID")"
    [ "$pss" -gt "$peak" ] && peak="$pss"
    elapsed="$(( $(now_ms) - t0 ))"

    if [ "$first" -eq 0 ]; then
      for p in $(listed_ports "$thread"); do
        if http_ok "$p"; then first="$elapsed"; break; fi
      done
    fi
    if [ "$first" -ne 0 ] && [ "$all" -eq 0 ]; then
      ports="$(listed_ports "$thread")"
      if [ -n "$ports" ]; then
        ready=1
        for p in $ports; do http_ok "$p" || ready=0; done
        [ "$ready" -eq 1 ] && all="$elapsed"
      fi
    fi
    [ "$all" -ne 0 ] && break
    [ "$elapsed" -gt "$(( timeout * 1000 ))" ] && break
    sleep 0.5
  done

  pss="$(tree_pss_kb "$UP_PID")"
  avail="$(mem_kb MemAvailable)"
  emit "$label" "$thread" "$(( $(now_ms) - t0 ))" "$(( pss * 1024 ))" \
    "first_ready_ms=$first all_ready_ms=$all steady_pss_kb=$pss peak_pss_kb=$peak mem_available_mb=$(( avail / 1024 ))"
  [ "$all" -eq 0 ] && log "warn: $thread not fully ready within ${timeout}s (first_ready=${first}ms)"
}

stop_thread() { # thread
  ( cd "$WORK/stack" && pot down "$PROFILE" --thread "$1" >/dev/null 2>&1 ) || true
  if [ -n "$UP_PID" ] && kill -0 "$UP_PID" 2>/dev/null; then
    kill "$UP_PID" 2>/dev/null || true
    wait "$UP_PID" 2>/dev/null || true
  fi
  UP_PID=""
}

phase_up()     { start_thread bench-up "$TIMEOUT_COLD" up; stop_thread bench-up; }
phase_resume() { start_thread bench-up "$TIMEOUT_WARM" resume; stop_thread bench-up; }

phase_residency() {
  local i avail thread
  for i in $(seq 1 "$THREADS"); do
    avail="$(mem_kb MemAvailable)"
    if [ "$(( avail / 1024 ))" -lt "$MIN_AVAIL_MB" ]; then
      log "stop: MemAvailable $(( avail / 1024 )) MB below ${MIN_AVAIL_MB} MB before thread $i"
      emit residency "stopped-at$i" 0 0 "mem_available_mb=$(( avail / 1024 )) below limit"
      break
    fi
    thread="bench-res-$i"
    start_thread "$thread" "$TIMEOUT_WARM" residency
  done
  for i in $(seq 1 "$THREADS"); do stop_thread "bench-res-$i"; done
}

# --- report ----------------------------------------------------------------

stats() {
  awk -F'\t' -v p="$1" '$1 == p { print $3 }' "$RAW" | sort -n | awk '
    { a[NR] = $1 }
    END {
      if (NR == 0) { print "0 0 0 0"; exit }
      m = (NR % 2) ? a[(NR + 1) / 2] : int((a[NR / 2] + a[NR / 2 + 1]) / 2)
      printf "%d %d %d %d\n", NR, a[1], m, a[NR]
    }'
}

report() {
  local phase n min med max
  printf '\n## pot benchmark: %s (%s)\n\n' "$BASE" "$PROFILE"
  printf '| phase | n | min | median | max |\n|---|---:|---:|---:|---:|\n'
  for phase in plan clone worktree worktree-manual worktree-clean up resume; do
    read -r n min med max <<<"$(stats "$phase")"
    [ "${n:-0}" -eq 0 ] && continue
    printf '| %s | %s | %s | %s | %s |\n' "$phase" "$n" "$(fmt_ms "$min")" "$(fmt_ms "$med")" "$(fmt_ms "$max")"
  done

  printf '\n**Disk**\n\n| item | median bytes | note |\n|---|---:|---|\n'
  local p bytes note
  for p in clone worktree worktree-manual worktree-clean; do
    bytes="$(awk -F'\t' -v p="$p" '$1 == p { print $4 }' "$RAW" | sort -n |
      awk '{ a[NR] = $1 } END { if (NR) print a[int((NR + 1) / 2)] }')"
    note="$(awk -F'\t' -v p="$p" '$1 == p { print $5; exit }' "$RAW")"
    [ -n "$bytes" ] && printf '| %s | %d | %s |\n' "$p" "$bytes" "$note"
  done
  awk -F'\t' '$1 == "observe" { printf "| observe %s | %d | %s |\n", $2, $4, $5 }' "$RAW"

  if awk -F'\t' '$1 == "copy" { found = 1 } END { exit !found }' "$RAW"; then
    printf '\n**Copy from the seed thread**\n\n| repo | time | apparent | real (df) |\n|---|---:|---:|---:|\n'
    awk -F'\t' '$1 == "copy" {
      n = split($5, kv, " ");
      for (i = 1; i <= n; i++) { split(kv[i], p, "="); v[p[1]] = p[2] }
      printf "| %s | %s | %d | %d |\n", $2, $3, $4, v["real_bytes"]
    }' "$RAW"
  fi

  local leftovers
  leftovers="$(awk -F'\t' '$1 == "clean-leftover" { s += $4 } END { print s + 0 }' "$RAW")"
  printf '\nClean leftovers (directories, worktrees, branches): **%s**\n' "$leftovers"

  printf '\n**Residency**\n\n| thread | steady PSS | peak PSS | MemAvailable |\n|---|---:|---:|---:|\n'
  awk -F'\t' '$1 == "residency" && $2 != "stopped-at" {
    n = split($5, kv, " ");
    for (i = 1; i <= n; i++) { split(kv[i], p, "="); v[p[1]] = p[2] }
    printf "| %s | %.1f GiB | %.1f GiB | %s MB |\n", $2,
      v["steady_pss_kb"] / 1048576, v["peak_pss_kb"] / 1048576, v["mem_available_mb"]
  }' "$RAW"
  awk -F'\t' '$1 == "residency" && $2 == "stopped-at" { printf "\nStopped: %s\n", $5 }' "$RAW"

  printf '\nHost: %s, %s CPUs, %s MB RAM, %s MB swap, fs %s\n' \
    "$(awk -F'\t' '$1=="host"{print $2}' "$WORK/meta.tsv")" \
    "$(awk -F'\t' '$1=="cpu_count"{print $2}' "$WORK/meta.tsv")" \
    "$(awk -F'\t' '$1=="mem_total_mb"{print $2}' "$WORK/meta.tsv")" \
    "$(awk -F'\t' '$1=="swap_total_mb"{print $2}' "$WORK/meta.tsv")" \
    "$(awk -F'\t' '$1=="work_fs"{print $2}' "$WORK/meta.tsv")"
  printf 'Versions: %s | %s | %s\n' \
    "$(awk -F'\t' '$1=="pot"{print $2}' "$WORK/meta.tsv")" \
    "$(awk -F'\t' '$1=="wt"{print $2}' "$WORK/meta.tsv")" \
    "$(awk -F'\t' '$1=="devenv"{print $2}' "$WORK/meta.tsv")"
  printf '\nRaw samples: %s%s\n' "$RAW" "$([ "$KEEP" -eq 1 ] && echo '' || echo ' (removed; pass --keep)')"
}

summary_json() { # path
  local out="$1" phase n min med max
  : >"$WORK/timing.jsonl"
  for phase in plan clone worktree worktree-manual worktree-clean up resume; do
    read -r n min med max <<<"$(stats "$phase")"
    [ "${n:-0}" -eq 0 ] && continue
    printf '{"phase":"%s","n":%s,"min_ms":%s,"median_ms":%s,"max_ms":%s}\n' \
      "$phase" "$n" "$min" "$med" "$max" >>"$WORK/timing.jsonl"
  done
  jq -s '.' "$WORK/timing.jsonl" >"$WORK/timing.json"
  jq -R -s 'split("\n") | map(select(length > 0) | split("\t") |
      {phase: .[0], label: .[1], ms: (.[2] | tonumber? // 0),
       bytes: (.[3] | tonumber? // 0), note: (.[4] // "")})' "$RAW" >"$WORK/samples.json"
  jq -R -s 'split("\n") | map(select(length > 0) | split("\t") |
      {(.[0]): .[1]}) | add' "$WORK/meta.tsv" >"$WORK/meta.json"
  jq -n --slurpfile meta "$WORK/meta.json" \
        --slurpfile timing "$WORK/timing.json" \
        --slurpfile samples "$WORK/samples.json" \
        '{meta: $meta[0], timing: $timing[0], samples: $samples[0]}' >"$out"
  log "wrote $out"
}

# --- gates -----------------------------------------------------------------

estimate_bytes() {
  local t b biggest=0
  for t in "$BASE"/threads/*; do
    [ -d "$t" ] || continue
    b="$(du_b "$t")"
    [ "$b" -gt "$biggest" ] && biggest="$b"
  done
  [ "$biggest" -eq 0 ] && biggest=$((12 * 1024 * 1024 * 1024))
  printf '%s' "$biggest"
}

gate_light() {
  local repos avail need
  repos="$(du_b "$BASE/repos")"
  [ "$repos" -eq 0 ] && repos=$((64 * 1024 * 1024))
  avail="$(avail_b "$WORK")"
  need=$((repos * 4 + 256 * 1024 * 1024))
  log "disk: light phases need ~$(fmt_b "$need"), available $(fmt_b "$avail")"
  [ "$avail" -lt "$need" ] && [ "$FORCE_DISK" -eq 0 ] && return 1
  return 0
}

gate_heavy() {
  local per avail need
  per="$(estimate_bytes)"
  avail="$(avail_b "$WORK")"
  need="$(awk -v p="$per" -v n="$THREADS" 'BEGIN { printf "%.0f", p * (n + 1) * 1.2 }')"
  log "disk: full phases need ~$(fmt_b "$need") for $((THREADS + 1)) threads at $(fmt_b "$per") each, available $(fmt_b "$avail")"
  if [ "$avail" -lt "$need" ] && [ "$FORCE_DISK" -eq 0 ]; then
    log "skip: up/resume/residency (free space, or pass --force-disk)"
    return 1
  fi
  return 0
}

# --- run -------------------------------------------------------------------

phase_observe
prepare_stack
warm_clones

if gate_light; then
  phase_plan
  phase_clone
  phase_worktree
  phase_manual
  [ "$COPY" -eq 1 ] && phase_copy
else
  log "skip: plan/clone/worktree (not enough free space; --force-disk overrides)"
fi

if [ "$FULL" -eq 1 ]; then
  if gate_heavy; then
    phase_up
    phase_resume
    phase_residency
  fi
else
  log "skip: up/resume/residency (pass --full; each thread pays a full build)"
fi

report
if [ -n "$JSON_OUT" ]; then
  summary_json "$JSON_OUT"
elif [ "$KEEP" -eq 1 ]; then
  summary_json "$WORK/results.json"
fi
