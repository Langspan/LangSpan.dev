#!/usr/bin/env sh
# The landing gate's test names (issue #877). `langspan land` refuses a
# landing only for failures its base lacks: the gate names its failed tests
# in LANGSPAN_GATE_FAILURES, and the base runs only those, named in
# LANGSPAN_GATE_ONLY (docs/usage/checks-and-landing.md).
#
#   gate-tests.sh names LOG    the tests a nextest run's summary in LOG names
#                              as failed every try, as "BINARY_ID TEST", one
#                              per line; flaky ones, which passed a later
#                              try, are left out
#   gate-tests.sh filter FILE  a nextest filterset that selects exactly the
#                              tests FILE names, one "BINARY_ID TEST" per line
#
# The names are data: one that isn't a plain binary ID and test name is
# refused, so it can't change the filterset.
set -eu
usage() {
  echo "usage: gate-tests.sh names LOG | gate-tests.sh filter FILE" >&2
  exit 2
}
[ $# -eq 2 ] || usage
case $1 in
  names)
    # After "Summary [", each line with a "] " is one test's final status:
    # "  TRY 3 FAIL [   0.005s] (2/3) langspan::graph tests::x".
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
