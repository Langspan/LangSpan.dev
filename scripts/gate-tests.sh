#!/usr/bin/env sh
set -eu
usage() {
  echo "usage: gate-tests.sh names LOG | gate-tests.sh filter FILE" >&2
  exit 2
}
[ $# -eq 2 ] || usage
case $1 in
  names)
    awk '
      /^ *Summary \[/ { summary = 1; next }
      summary && /\] / {
        status = $0
        sub(/\[.*/, "", status)
        if (status ~ /FLAKY|PASS|SKIP|SLOW/) next
        line = $0
        sub(/^[^]]*\] +/, "", line)
        sub(/^\( *[0-9]+\/[0-9]+\) +/, "", line)
        print line
      }
    ' "$2" | sort -u
    ;;
  filter)
    filter=
    while IFS= read -r name || [ -n "$name" ]; do
      [ -n "$name" ] || continue
      if ! printf '%s\n' "$name" | grep -Eqx '[A-Za-z0-9_.:/-]+ [A-Za-z0-9_:]+'; then
        echo "gate-tests.sh: '$name' is not a binary ID and a test name" >&2
        exit 1
      fi
      binary=${name%% *}
      test=${name#* }
      term="(binary_id(=$binary) & test(=$test))"
      filter=${filter:+$filter | }$term
    done <"$2"
    if [ -z "$filter" ]; then
      echo "gate-tests.sh: $2 names no test" >&2
      exit 1
    fi
    printf '%s\n' "$filter"
    ;;
  *) usage ;;
esac
