#!/usr/bin/env sh
# The full local check, and what CI runs. Cheapest first, so a failure shows
# as early as it can.
#
# LANGSPAN_CHECK_LANE picks the lane (docs/development-process.md#which-tests-run-when):
# `full`, the default, runs everything; `fast`, a pull request's lane, runs
# format, dependency policy, lint and the fast tests (nextest profile
# ci-fast unless NEXTEST_PROFILE says otherwise), and leaves the other
# tests and the demonstration to the push to main.
#
# CI splits the full lane in two, so the suite is built once per platform
# and its tests run in parallel shards (.github/workflows/check.yml), and
# the landing gate does the same locally (ADR 0061):
# `build` runs everything `full` does except the tests themselves, building
# them into the nextest archive LANGSPAN_TEST_ARCHIVE instead; `shard` runs
# only the tests of that archive that the partition LANGSPAN_TEST_PARTITION
# (`time:K/N`: shard K of N, by measured test time; gate-checks ci-shards)
# selects. `leftovers` runs only the leftover-process sweep, so the gate can
# finish several shards then sweep once.
#
# `lint` runs only lint, the two clippy passes, and LANGSPAN_CHECK_LINT=false
# skips them in the other lanes: CI's Linux lint job runs them beside the
# Linux build job, which sets that, so neither waits for the other.
#
# LANGSPAN_CHECK_RELEASE=false skips the release build and the demonstration
# on it. CI sets that except on the nightly run; nothing else reads the
# release binary, and the release workflow builds its own.
# Unset, both run in the full lane.
#
# LANGSPAN_CHECK_PORTABLE=false skips the checks whose result doesn't depend
# on the platform: format, dependency policy, advisories, unused
# dependencies and the docs. CI's macOS job sets it, since Linux runs them
# on the same commit; lint, the build and the tests still run.
set -eu
policy_scripts=${LANGSPAN_GATE_POLICY:-.}/scripts
gate_checks() {
  bash "$policy_scripts/gate-checks.sh" "$@"
}
lane=${LANGSPAN_CHECK_LANE:-full}
portable=${LANGSPAN_CHECK_PORTABLE:-true}
case $portable in
  true | false) ;;
  *)
    echo "check.sh: LANGSPAN_CHECK_PORTABLE is '$portable'; set it to true or false" >&2
    exit 2
    ;;
esac
lint=${LANGSPAN_CHECK_LINT:-true}
case $lint in
  true | false) ;;
  *)
    echo "check.sh: LANGSPAN_CHECK_LINT is '$lint'; set it to true or false" >&2
    exit 2
    ;;
esac
case $lane in
  full) ;;
  leftovers) ;;
  lint)
    if [ "$lint" = false ]; then
      echo "check.sh: the lint lane runs only lint, which LANGSPAN_CHECK_LINT=false skips; unset one of them" >&2
      exit 2
    fi
    ;;
  fast)
    : "${NEXTEST_PROFILE:=ci-fast}"
    export NEXTEST_PROFILE
    ;;
  build | shard)
    if [ -z "${LANGSPAN_TEST_ARCHIVE:-}" ]; then
      echo "check.sh: the $lane lane needs LANGSPAN_TEST_ARCHIVE, the nextest archive's path" >&2
      exit 2
    fi
    if [ "$lane" = build ]; then LANGSPAN_TEST_STAGE=archive; else LANGSPAN_TEST_STAGE=shard; fi
    export LANGSPAN_TEST_STAGE
    ;;
  *)
    echo "check.sh: LANGSPAN_CHECK_LANE is '$lane'; set it to fast, full, build, shard, lint or leftovers" >&2
    exit 2
    ;;
esac
partition=${LANGSPAN_TEST_PARTITION:-}
if [ "$lane" = shard ]; then
  case $partition in
    time:[1-9]*/[1-9]*) ;;
    *)
      echo "check.sh: LANGSPAN_TEST_PARTITION is '$partition'; the shard lane needs time:K/N" >&2
      exit 2
      ;;
  esac
fi

# Each lane ends here. It fails while a process this check started, whose
# arguments name the target directory as given or resolved (issue #313),
# still runs 5 s after the checks: one this shell started, or an orphan
# (parent PID 1, or a Linux user systemd) whose matching ancestors lead there.
# One with a live parent outside, such as a peer's `du`, isn't counted.
leftovers() {
  target=${CARGO_TARGET_DIR:-target}
  [ -d "$target" ] || return 0
  given=$(cd "$target" && pwd)/
  resolved=$(cd "$target" && pwd -P)/
  tries=0
  while :; do
    # The directories reach awk through the environment, so its own
    # arguments don't match.
    left=$(ps -ww -A -o pid= -o ppid= -o args= | G=$given R=$resolved S=$$ awk '
      { a = $0; sub(/^ *[0-9]+ +[0-9]+ /, "", a)
        up[$1] = $2; cmd[$1] = a; named[$1] = index(a, ENVIRON["G"]) || index(a, ENVIRON["R"]) }
      END {
        for (p in named) {
          if (!named[p]) continue
          top = p
          for (n = 0; n < 500 && (up[top] in named) && named[up[top]]; n++) top = up[top]
          mine = 0
          q = up[p]; for (n = 0; n < 500 && q > 1; n++) { if (q == ENVIRON["S"]) mine = 1; q = up[q] }
          if (mine || up[top] == 1 || cmd[up[top]] ~ /(^|\/)systemd --user/) print p, cmd[p]
        }
      }')
    if [ -z "$left" ]; then return 0; fi
    tries=$((tries + 1))
    if [ "$tries" -ge 10 ]; then
      echo "check.sh: these processes started from $given are still running after the checks:" >&2
      printf '%s\n' "$left" >&2
      echo "check.sh: a test or the demonstration left them behind; stop them with kill PID, and fix the test that starts one without stopping it" >&2
      return 1
    fi
    sleep 0.5
  done
}

# leftovers: only the post-check process sweep. The landing gate runs several
# shards in one checkout and calls this once after they all finish
# (LANGSPAN_CHECK_SKIP_LEFTOVERS=true on each shard).
if [ "$lane" = leftovers ]; then
  leftovers
  exit 0
fi

# A shard runs its part of the tests the build lane archived, under the
# same foreign home, and nothing else: the build lane ran the other checks.
if [ "$lane" = shard ]; then
  LANGSPAN_TEST_SHARD=${partition#time:} sh "$policy_scripts/test-foreign-home.sh"
  if [ "${LANGSPAN_CHECK_SKIP_LEFTOVERS:-}" != true ]; then
    leftovers
  fi
  exit 0
fi

clippy() {
  cargo clippy --workspace --all-targets --locked -- -D warnings
  # Code outside tests returns an error instead of panicking (issue #330);
  # tests may still unwrap, so this pass leaves them out.
  cargo clippy --workspace --lib --bins --locked -- -D warnings \
    -D clippy::unwrap_used -D clippy::expect_used -D clippy::panic \
    -D clippy::unreachable -D clippy::unimplemented
}
if [ "$lane" = lint ]; then
  clippy
  leftovers
  exit 0
fi

if [ "$portable" = true ]; then
  cargo fmt --all -- --check
  target=$(gate_checks land-target)
  if [ -n "${LANGSPAN_GATE_BASE:-}" ] || git rev-parse -q --verify "refs/langspan/land/$target" >/dev/null 2>&1 ||
    git rev-parse -q --verify "refs/remotes/$target" >/dev/null 2>&1; then
    gate_checks content --committed --blocklist "$policy_scripts/content-blocklist.txt" .
  else
    echo "check.sh: no $target and no LANGSPAN_GATE_BASE, so no commit messages to check"
  fi
  cargo deny --locked check
  # cargo-audit reads the RustSec database too, with the ignores deny.toml
  # lists (the script checks each has a reason and a review date still ahead).
  # Its warnings (unmaintained, unsound, yanked) fail, as cargo-deny's do.
  audit_flags=$(gate_checks advisory-ignores --audit-flags)
  # shellcheck disable=SC2086 # each flag and id is one word
  cargo audit --deny warnings $audit_flags
  # shellcheck disable=SC2086 # each flag and id is one word
  cargo audit --deny warnings $audit_flags --file tools/gate-checks/Cargo.lock
  # shellcheck disable=SC2086 # each flag and id is one word
  cargo audit --deny warnings $audit_flags --file tools/release-smoke/Cargo.lock
  # The advisory dry run (check.yml's advisory_dry_run input): the same
  # audit on a lockfile with a known advisory, so the lane fails here as it
  # would on a new one, without one on main.
  if [ "${LANGSPAN_ADVISORY_DRY_RUN:-}" = 1 ]; then
    # shellcheck disable=SC2086 # each flag and id is one word
    cargo audit --deny warnings $audit_flags --file tests/fixtures/advisory-dry-run/known-advisory.lock
  fi
  cargo machete
fi
if [ "$lint" = true ]; then
  clippy
fi
# A broken intra-doc link or any other rustdoc warning fails.
if [ "$portable" = true ]; then
  RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps --locked
fi
# The suite under cargo-nextest, with HOME at a read-only home holding a
# foreign LangSpan install, so no test can depend on the machine's own
# (issue #108). The build lane only builds the suite into its archive here,
# and runs the doc tests. The fast lane builds only the test targets its
# filter can select (scripts/ci-fast-targets.sh).
# Exit 86: only tests failed, each named in LANGSPAN_GATE_FAILURES (a
# landing's gate, scripts/land-gate.sh). The rest still runs, and the check
# ends with 86 when nothing else failed.
tests=0
set --
if [ "$lane" = fast ] && [ "${LANGSPAN_SELECT_MODE:-full}" = selected ] && [ -n "${LANGSPAN_SELECT_TARGETS:-}" ] && [ -n "${LANGSPAN_SELECT_FILTER:-}" ]; then
  ignore=
  case "$LANGSPAN_SELECT_FILTER" in
    *'kind(lib)'*'binary_id(langspan::setup)'*) ignore=--ignore-default-filter ;;
    *) if [ -n "${LANGSPAN_CHANGED_BINARIES:-}" ]; then
         ignore=--ignore-default-filter
         LANGSPAN_SELECT_FILTER="default() & ($LANGSPAN_SELECT_FILTER)"
       fi ;;
  esac
  # shellcheck disable=SC2086 # space-separated cargo target flags from gate-checks ci-shards select
  set -- $LANGSPAN_SELECT_TARGETS $ignore -E "$LANGSPAN_SELECT_FILTER"
elif [ "$lane" = fast ]; then
  # An assignment, so the script's failure stops the check.
  targets=$(sh "$policy_scripts/ci-fast-targets.sh")
  # shellcheck disable=SC2086 # one argument per line, none with a space
  set -- $targets
  if [ -n "${LANGSPAN_CHANGED_BINARIES:-}" ]; then
    case " $* " in
      *' --ignore-default-filter '*) ;;
      *) set -- "$@" --ignore-default-filter -E 'default()' ;;
    esac
  fi
fi
changed_report=
if [ "$lane" = fast ] && [ -n "${LANGSPAN_CHANGED_BINARIES:-}" ]; then
  changed_report="${CARGO_TARGET_DIR:-target}/nextest/$NEXTEST_PROFILE/junit.xml"
  rm -f "$changed_report"
  for id in ${LANGSPAN_CHANGED_BINARIES:-}; do
    set -- "$@" --test "${id##*::}" -E "binary_id(=$id) - test(/(^|::)slow_/)"
  done
fi
sh "$policy_scripts/test-foreign-home.sh" "$@" || tests=$?
case $tests in
  0 | 86) ;;
  *) exit "$tests" ;;
esac
if [ -n "$changed_report" ]; then
  if [ -n "${LANGSPAN_GATE_POLICY:-}" ] && [ "$(uname -s)" = Darwin ]; then
    set -- --config-file "$LANGSPAN_GATE_POLICY/.config/nextest.toml" "$@"
  fi
  NEXTEST_USER_CONFIG_FILE=none python3 - "$changed_report" "$@" <<'PY'
import json
import os
import re
import subprocess
import sys
import xml.etree.ElementTree as ET

ran = {
    suite.get("name")
    for suite in ET.parse(sys.argv[1]).iter("testsuite")
    if any(case.find("skipped") is None for case in suite.findall("testcase"))
}
missing = set(os.environ["LANGSPAN_CHANGED_BINARIES"].split()) - ran

def suites(*extra):
    args = ["cargo", "nextest", "list", "--workspace", "--locked", "--message-format", "json"]
    return json.loads(subprocess.check_output([*args, *sys.argv[2:], *extra]))["rust-suites"]

def listed(listing):
    return {binary for binary, suite in listing.items()
            if any(case["filter-match"]["status"] == "matches" for case in suite["testcases"].values())}

def all_slow(suite):
    names = [name for name, case in suite["testcases"].items() if not case.get("ignored")]
    return bool(names) and all(re.search(r"(^|::)slow_", name) for name in names)

if missing:
    listing = suites()
    runnable = listed(listing)
    ignored_only = (missing - runnable) & listed(suites("--run-ignored", "only"))
    slow_only = {b for b in missing - runnable - ignored_only if b in listing and all_slow(listing[b])}
    for kind, binaries in (("ignored", ignored_only), ("slow", slow_only)):
        for binary in sorted(binaries):
            message = f"selected, all tests {kind}: {binary}"
            print(message)
            if summary := os.environ.get("GITHUB_STEP_SUMMARY"):
                with open(summary, "a", encoding="utf-8") as file:
                    print(message, file=file)
    for binary in sorted(missing - ignored_only - slow_only):
        print(f"changed test binary {binary} selected but 0 tests run", file=sys.stderr)
    sys.exit(bool(missing - ignored_only - slow_only))
PY
fi
if [ "$lane" = fast ]; then
  leftovers
  echo "check.sh: fast lane done; the other tests and the demonstration run on main after the merge"
  exit "$tests"
fi
# The integration tests run the langspan binary, so the test build has just
# built target/debug/langspan. No separate `cargo build`: its features
# resolve without the dev-dependencies, so it would relink the binary (and
# the next test build would relink it back) for no extra coverage. The
# release build below is the plain build. Both are under CARGO_TARGET_DIR
# when that is set, as a landing's gate sets it.
target=${CARGO_TARGET_DIR:-target}
LANGSPAN=$target/debug/langspan bash "$policy_scripts/demo-two-developers.sh"
if [ "${LANGSPAN_CHECK_RELEASE:-true}" != false ]; then
  cargo build --workspace --release --locked
  LANGSPAN=$target/release/langspan bash "$policy_scripts/demo-two-developers.sh"
fi
# Only named tests failed: the gate reads them from LANGSPAN_GATE_FAILURES.
if [ "$tests" = 86 ]; then
  leftovers
  exit 86
fi
leftovers
