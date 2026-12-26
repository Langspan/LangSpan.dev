#!/usr/bin/env bash
set -euo pipefail

: "${GITHUB_OUTPUT:?set GITHUB_OUTPUT to the step output file}"
target=${CARGO_TARGET_DIR:-target}
built=$target/${1:-debug/langspan}
if ! compgen -G "$built" >/dev/null; then
  echo "build cache: this run built nothing it caches ($built is missing), so it saves nothing; the next run on main that builds it saves instead"
  echo "save=false" >> "$GITHUB_OUTPUT"
  exit 0
fi
cargo clean --locked --workspace
rm -rf "$target/release" "$target/nextest" "$target/doc"
bash "$(dirname "$0")/ci-cache-size.sh"
