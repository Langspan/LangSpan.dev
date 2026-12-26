#!/usr/bin/env bash
set -euo pipefail
dir=${1:?usage: ci-shard-results.sh DIR}
here=$(dirname "$0")

failed_tests() {
  python3 -I -B - "$1" <<'PY'
import os
import sys
import xml.etree.ElementTree as ElementTree

path = sys.argv[1]
size = os.path.getsize(path)
if size > 64 * 1024 * 1024:
    sys.exit(f"{path} is {size} bytes, over the 64 MiB bound; check what wrote it")
failed = [
    f"{case.get('classname')} {case.get('name')}"
    for case in ElementTree.parse(path).getroot().iter("testcase")
    if case.find("failure") is not None or case.find("error") is not None
]
for name in failed[:50]:
    print(name)
if len(failed) > 50:
    print(f"and {len(failed) - 50} more; the run's JUnit report lists them all")
PY
}

flaky="" failed=""
for junit in "$dir"/*/junit.xml; do
  [ -e "$junit" ] || continue
  flaky+=$(env -u GITHUB_OUTPUT -u GITHUB_STEP_SUMMARY bash "$here/gate-checks.sh" flaky-tests "$junit")$'\n'
  failed+=$(failed_tests "$junit")$'\n'
done
flaky=$(printf '%s' "$flaky" | sed '/^$/d')
failed=$(printf '%s' "$failed" | sed '/^$/d')
if [ -n "${GITHUB_OUTPUT:-}" ]; then
  for name in flaky failed; do
    delimiter="END_$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')"
    printf '%s<<%s\n%s\n%s\n' "$name" "$delimiter" "${!name}" "$delimiter" >>"$GITHUB_OUTPUT"
  done
fi

if [ "${BUILD:-}" != success ]; then
  verdict="the build job ended with '${BUILD:-}', so no shard's result counts; its log says what failed"
elif [ -n "${LINT+set}" ] && [[ ! "$LINT" =~ ^success( success)*$ ]]; then
  verdict="the lint or gate-checks job ended with '$LINT'; its log says what failed"
elif [ "${TESTS:-}" = success ]; then
  verdict=""
elif [ "${TESTS:-}" = skipped ] && { [[ "${EVENT:-}" == pull_request || "${EVENT:-}" == land ]] || [ "${CODE:-}" = false ]; }; then
  verdict=""
else
  verdict="the test shards ended with '${TESTS:-}'; open the failed shard's log, or the failed tests below"
fi
summary=${GITHUB_STEP_SUMMARY:-/dev/null}
parts=" ${BUILD:-} ${LINT:-} ${TESTS:-} "
if [ -n "$verdict" ] && [ "${EVENT:-}" = pull_request ] && [ -n "${PR_NUMBER:-}" ] \
  && [[ "$parts" == *" cancelled "* ]] && [[ "$parts" != *" failure "* ]]; then
  pull_request_head=$(gh api "repos/${GH_REPO:?}/pulls/$PR_NUMBER" --jq .head.sha 2>/dev/null || true)
  if [[ "$pull_request_head" =~ ^[0-9a-f]{40}$ ]] && [[ "${RUN_HEAD:-}" =~ ^[0-9a-f]{40}$ ]] \
    && [ "$pull_request_head" != "$RUN_HEAD" ]; then
    echo "ci-shard-results: $RUN_HEAD was superseded by $pull_request_head, nothing to judge; the run on the newer head of pull request #$PR_NUMBER judges it" | tee -a "$summary"
    exit 0
  fi
fi
if [ -z "$verdict" ]; then
  echo "ci-shard-results: passed (build ${BUILD}${LINT+, lint $LINT}, shards ${TESTS})" | tee -a "$summary"
  exit 0
fi
{
  echo "ci-shard-results: failed: $verdict"
  if [ -n "$failed" ]; then printf 'Failed tests:\n%s\n' "$failed"; fi
} | tee -a "$summary" >&2
exit 1
