#!/usr/bin/env sh
set -eu
cd "${CARGO_TARGET_DIR:-target}/debug" 2>/dev/null || exit 0
program=./langspan
[ -f "$program" ] || exit 0
for built in build/langspan/*/out/langspan; do
  if cmp -s "$built" "$program"; then
    [ -L "$program" ] || ln -sf "$built" "$program"
    chmod a-w "$program"
    break
  fi
done
"$program" --version >/dev/null
