#!/usr/bin/env sh
# nextest runs this before the first test (.config/nextest.toml). macOS
# examines an executable file when it first starts, for up to 14 s, and
# every cargo run, also one that builds nothing, puts a new copy at
# debug/langspan: the first tests waited for that inside their own limits.
# A hard link to the file the build wrote stays, and is examined once. It is
# read-only, so that tests can link to it without one writing into it.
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
