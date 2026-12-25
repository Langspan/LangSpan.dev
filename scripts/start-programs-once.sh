#!/usr/bin/env sh
set -eu
program=${CARGO_TARGET_DIR:-target}/debug/langspan
[ -f "$program" ] || exit 0
for built in "${program%/*}"/build/langspan/*/out/langspan; do
  if cmp -s "$built" "$program"; then
    [ "$built" -ef "$program" ] || ln -f "$built" "$program"
    chmod a-w "$program"
    break
  fi
done
"$program" --version >/dev/null
