#!/usr/bin/env bash
set -euo pipefail
scripts=$(CDPATH= cd -- "$(dirname "$0")" && pwd -P)
root=${scripts%/*}
tool=$root/tools/gate-checks
limit=${LANGSPAN_GATE_CHECKS_BUILD_SECONDS:-600}
cache=${LANGSPAN_GATE_CHECKS_CACHE:-}
if [ -z "$cache" ]; then
  if [ -n "${XDG_CACHE_HOME:-}" ]; then
    cache=$XDG_CACHE_HOME/langspan/gate-checks
  elif [ "$(uname -s)" = Darwin ]; then
    cache=$HOME/Library/Caches/langspan/gate-checks
  else
    cache=$HOME/.cache/langspan/gate-checks
  fi
fi

expired() {
  echo "land-gate: building tools/gate-checks $1; stopping the gate" >&2
  kill -KILL 0
}

fingerprint() (
  cd "$root"
  inputs=$(
    for input in tools/gate-checks/Cargo.toml tools/gate-checks/Cargo.lock rust-toolchain.toml; do
      if [ -f "$input" ]; then echo "$input"; fi
    done
    find tools/gate-checks/src -type f -name '*.rs' | LC_ALL=C sort
  )
  {
    printf '%s\n' "$inputs"
    printf '%s\n' "$inputs" | git hash-object --no-filters --stdin-paths
  } | git hash-object --stdin | cut -c1-20
)
key=$(fingerprint)
if [ -z "$key" ]; then
  echo "gate-checks: could not compute the cache key of tools/gate-checks" >&2
  exit 1
fi
dir=$cache/$key
binary=$dir/gate-checks

run() {
  touch "$dir"
  if [ "${1:-}" = --binary ]; then
    printf '%s\n' "$binary"
    exit 0
  fi
  LANGSPAN_GATE_CHECKS_POLICY=$root
  export LANGSPAN_GATE_CHECKS_POLICY
  exec "$binary" "$@"
}

mkdir -p "$dir"
if [ -x "$binary" ]; then run "$@"; fi

deadline=$(($(date +%s) + limit))
lock=$dir/build.lock

only_this_waiter_removes_lock_of() {
  mkdir "$lock/over-$1" 2>/dev/null || return 1
  if [ "$(cat "$lock/pid" 2>/dev/null || :)" != "$1" ]; then
    rmdir "$lock/over-$1" 2>/dev/null || :
    return 1
  fi
  mv "$lock" "$lock.$$"
  rm -rf "$lock.$$"
}

while ! mkdir "$lock" 2>/dev/null; do
  holder=$(cat "$lock/pid" 2>/dev/null || :)
  if [ -n "$holder" ] && ! kill -0 "$holder" 2>/dev/null; then
    if only_this_waiter_removes_lock_of "$holder"; then continue; fi
  fi
  if [ "$(date +%s)" -ge "$deadline" ]; then
    expired "waited past its deadline for the build lock"
  fi
  sleep 0.05
done
echo $$ >"$lock/pid"
trap 'rm -rf "$lock"' EXIT
trap 'expired "was interrupted"' INT TERM HUP
if [ ! -x "$binary" ]; then
  target=$dir/target
  (
    unset RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER RUSTFLAGS CARGO_ENCODED_RUSTFLAGS \
      CARGO_TARGET_DIR RUSTUP_TOOLCHAIN CARGO_INCREMENTAL
    for name in $(env | sed -n 's/^\(CARGO_PROFILE_[A-Za-z0-9_]*\)=.*/\1/p;s/^\(CARGO_BUILD_[A-Za-z0-9_]*\)=.*/\1/p'); do
      if [ "$name" != CARGO_BUILD_JOBS ]; then unset "$name"; fi
    done
    cd "$tool"
    exec cargo build --release --locked --manifest-path "$tool/Cargo.toml" --target-dir "$target"
  ) &
  cargo=$!
  left=$((deadline - $(date +%s)))
  if [ "$left" -lt 1 ]; then left=1; fi
  (
    trap 'kill "$timer" 2>/dev/null; exit 0' TERM
    sleep "$left" &
    timer=$!
    wait "$timer"
    expired "passed its deadline"
  ) &
  watchdog=$!
  built=0
  wait "$cargo" || built=$?
  kill "$watchdog" 2>/dev/null || :
  wait "$watchdog" 2>/dev/null || :
  if [ "$built" != 0 ]; then exit "$built"; fi
  if [ "$(fingerprint)" != "$key" ]; then
    rm -rf "$target"
    echo "gate-checks: tools/gate-checks changed while it was built; run it again" >&2
    exit 1
  fi
  temp=$dir/.gate-checks-$$
  cp "$target/release/gate-checks" "$temp"
  mv -f "$temp" "$binary"
  rm -rf "$target"
fi
rm -rf "$lock"
trap - EXIT INT TERM HUP
find "$cache" -mindepth 1 -maxdepth 1 ! -name "$key" -mmin +60 -exec rm -rf {} + 2>/dev/null || :
run "$@"
