#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Measure workspace line coverage under cargo-llvm-cov and cargo-nextest and hold
it to the floor in scripts/coverage-baseline.tsv.

Usage: bash scripts/coverage.sh [DIR]
  DIR  output directory for production.lcov, all.lcov and report.md
       (default: target/coverage)

Needs cargo-llvm-cov, cargo-nextest, and rustup's llvm-tools component.
EOF
}

case "${1:-}" in
  -h | --help) usage; exit 0 ;;
esac

out=${1:-target/coverage}
host=$(rustc -vV | sed -n 's/^host: //p')
tools="$(rustc --print sysroot)/lib/rustlib/$host/bin"
export LLVM_COV="$tools/llvm-cov" LLVM_PROFDATA="$tools/llvm-profdata"
if [ ! -x "$LLVM_COV" ] || [ ! -x "$LLVM_PROFDATA" ]; then
  echo "coverage.sh: no llvm-cov in $tools; run: rustup component add llvm-tools" >&2
  exit 1
fi
# Tests stop coordinators with SIGKILL, skipping the profile exit hook, so
# continuous profiling (%c) is required; macOS needs page-aligned sections and
# Linux needs runtime counter relocation.
export LLVM_PROFILE_FILE_NAME='langspan-%c%16m.profraw'
case "$(uname -s)" in
  Darwin)
    for section in cnts data bits; do
      RUSTFLAGS="${RUSTFLAGS:-} -C link-arg=-Wl,-sectalign,__DATA,__llvm_prf_$section,0x4000"
    done
    ;;
  *) RUSTFLAGS="${RUSTFLAGS:-} -C llvm-args=-runtime-counter-relocation" ;;
esac
export RUSTFLAGS
export LANGSPAN_BENCH_DRY_RUNS=skip
export NEXTEST_USER_CONFIG_FILE=none

# One instrumented environment for the build, the run and the listing, in a
# target directory of its own: show-env puts the profiles in
# CARGO_LLVM_COV_TARGET_DIR, which follows CARGO_TARGET_DIR.
export CARGO_TARGET_DIR=$PWD/target/llvm-cov-target
eval "$(cargo llvm-cov show-env --sh)"
target=$CARGO_LLVM_COV_TARGET_DIR
cargo llvm-cov clean --workspace
status=0
cargo nextest run --workspace --locked || status=$?

mkdir -p "$out"
shopt -s nullglob
profiles=("$target"/*.profraw)
if [ "${#profiles[@]}" -eq 0 ]; then
  echo "coverage.sh: the tests wrote no profiles to $target; check LLVM_PROFILE_FILE (${LLVM_PROFILE_FILE:-unset})" >&2
  exit 1
fi
"$LLVM_PROFDATA" merge -sparse "${profiles[@]}" -o "$out/langspan.profdata"
cargo nextest list --workspace --locked \
  --list-type binaries-only --message-format json >"$out/binaries.json"

export_lcov() {
  local file=$1
  shift
  local objects=(-object "$CARGO_TARGET_DIR/debug/langspan")
  while IFS= read -r binary; do
    objects+=(-object "$binary")
  done < <(python3 -I -c '
import json, sys
kinds = sys.argv[2:]
for b in json.load(open(sys.argv[1]))["rust-binaries"].values():
    if b["kind"] in kinds:
        print(b["binary-path"])
' "$out/binaries.json" "$@")
  "$LLVM_COV" export -format=lcov -instr-profile "$out/langspan.profdata" \
    -ignore-filename-regex '/(\.cargo|\.rustup|rustc)/' "${objects[@]}" >"$out/$file"
}
export_lcov production.lcov test
export_lcov all.lcov test lib bin proc-macro
python3 -I -B scripts/coverage-report.py --prepare . "$out"

report=0
python3 -I -B scripts/coverage-report.py . "$out" >"$out/report.md" || report=$?
cat "$out/report.md"
if [ "$status" -ne 0 ]; then
  echo "coverage.sh: a test failed (exit $status), so the figures above are low" >&2
  exit "$status"
fi
exit "$report"
