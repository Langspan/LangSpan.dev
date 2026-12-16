#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Run cargo-fuzz targets locally for longer than the nightly job does, each on a
scratch copy of its committed seeds, so the seeds in fuzz/corpus stay as they are.

Usage: bash scripts/fuzz-local.sh [SECONDS] [TARGET...]
  SECONDS  how long to run each target (default: 600)
  TARGET   targets to run (default: every target `cargo fuzz list` names)

Needs a nightly toolchain and `cargo install --locked cargo-fuzz --version 0.13.1`.
A crash is written to fuzz/artifacts/<target>/ and stops the run; reproduce it with
`cargo +nightly fuzz run <target> fuzz/artifacts/<target>/<file>`, then add a
minimized regression test and the fix.
EOF
}

case "${1:-}" in
  -h|--help) usage; exit 0 ;;
esac

seconds="${1:-600}"
[ "$#" -gt 0 ] && shift
if ! [[ "$seconds" =~ ^[0-9]+$ ]]; then
  usage >&2
  exit 2
fi

root="$(git rev-parse --show-toplevel)"
cd "$root"
if [ "$#" -gt 0 ]; then
  targets=("$@")
else
  listed="$(cargo +nightly fuzz list)"
  targets=()
  while IFS= read -r target; do
    [ -n "$target" ] && targets+=("$target")
  done <<<"$listed"
fi
if [ "${#targets[@]}" -eq 0 ]; then
  echo "no fuzz targets to run" >&2
  exit 1
fi

for target in "${targets[@]}"; do
  scratch="target/fuzz-corpus/$target"
  mkdir -p "$scratch"
  cp -R "fuzz/corpus/$target/." "$scratch/"
  echo "fuzzing $target for ${seconds}s"
  cargo +nightly fuzz run "$target" "$scratch" -- -max_total_time="$seconds"
done
