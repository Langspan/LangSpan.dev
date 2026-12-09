#!/usr/bin/env sh
set -eu

usage() {
  cat <<'EOF'
Run the test suite under cargo-nextest (and cargo test --doc) against a
read-only foreign HOME populated with LangSpan hooks for another state dir.

Usage: sh scripts/test-foreign-home.sh [NEXTEST_ARGS...]

Environment:
  NEXTEST_PROFILE       nextest profile name
  NEXTEST_RETRIES       nextest retry count
  LANGSPAN_TEST_STAGE   all (default), archive, or shard
  LANGSPAN_TEST_ARCHIVE archive file or directory for archive/shard stages
  LANGSPAN_TEST_SHARD   K/N shard selector when LANGSPAN_TEST_STAGE=shard
EOF
}

if [ "$#" -eq 1 ]; then
  case "$1" in
    -h | --help) usage; exit 0 ;;
  esac
fi

policy_scripts=${LANGSPAN_GATE_POLICY:-.}/scripts
: "${CARGO_HOME:=${HOME}/.cargo}"
: "${RUSTUP_HOME:=${HOME}/.rustup}"
export CARGO_HOME RUSTUP_HOME
export NEXTEST_USER_CONFIG_FILE=none
stage=${LANGSPAN_TEST_STAGE:-all}
case $stage in
  all) ;;
  archive | shard)
    archive=${LANGSPAN_TEST_ARCHIVE:-}
    if [ -z "$archive" ]; then
      echo "test-foreign-home.sh: the $stage stage needs LANGSPAN_TEST_ARCHIVE, the nextest archive's path" >&2
      exit 2
    fi
    if [ "$stage" = shard ] && [ -z "${LANGSPAN_TEST_SHARD:-}" ]; then
      echo "test-foreign-home.sh: the shard stage needs LANGSPAN_TEST_SHARD, the shard as K/N" >&2
      exit 2
    fi
    ;;
  *)
    echo "test-foreign-home.sh: LANGSPAN_TEST_STAGE is '$stage'; set it to all, archive or shard" >&2
    exit 2
    ;;
esac

if [ -n "${LANGSPAN_GATE_POLICY:-}" ] && [ "$(uname -s)" = Darwin ]; then
  set -- --config-file "$LANGSPAN_GATE_POLICY/.config/nextest.toml" "$@"
fi
case $stage in
  all)
    cargo nextest run --workspace --locked --no-run "$@"
    set -- --workspace --locked "$@"
    ;;
  archive)
    if [ -d "$archive" ]; then
      cargo nextest run --workspace --locked --no-run "$@"
      cargo nextest list --workspace --locked --list-type binaries-only \
        --message-format json "$@" >"$archive/binaries-metadata.json"
      cargo metadata --format-version 1 --locked >"$archive/cargo-metadata.json"
    else
      cargo nextest archive --workspace --locked --archive-file "$archive" "$@"
    fi
    ;;
  shard)
    # LANGSPAN_TEST_EXTRACT_TO (default `.`) is the extract root. The landing
    # gate gives each parallel shard its own directory so nextest metadata
    # and run state do not race. CI keeps the default and extracts in place.
    extract_to=${LANGSPAN_TEST_EXTRACT_TO:-.}
    if [ -d "$archive" ]; then
      nextest_dir=$extract_to/nextest
      mkdir -p "$nextest_dir"
      set -- --binaries-metadata "$archive/binaries-metadata.json" \
        --cargo-metadata "$archive/cargo-metadata.json" "$@"
    else
      cargo nextest run --archive-file "$archive" --workspace-remap . \
        --extract-to "$extract_to" --extract-overwrite --no-run
      if [ "$extract_to" = . ]; then
        nextest_dir=target/nextest
      else
        nextest_dir=$extract_to/target/nextest
      fi
      set -- --binaries-metadata "$nextest_dir/binaries-metadata.json" \
        --cargo-metadata "$nextest_dir/cargo-metadata.json" --workspace-remap . "$@"
      if [ "$extract_to" != . ]; then
        set -- "$@" --target-dir-remap "$extract_to/target"
      fi
    fi
    skip=
    if [ "${LANGSPAN_BENCH_DRY_RUNS:-}" = skip ]; then skip=--skip-dry-runs; fi
    if [ "${LANGSPAN_SELECT_MODE:-full}" = selected ] && [ -n "${LANGSPAN_SELECT_FILTER:-}" ]; then
      cargo nextest list "$@" --ignore-default-filter -E "$LANGSPAN_SELECT_FILTER" --message-format json >"$nextest_dir/all-tests.json"
    else
      cargo nextest list "$@" --message-format json >"$nextest_dir/all-tests.json"
    fi
    total_tests=$(python3 -I -B "$policy_scripts/ci-shards.py" count "$nextest_dir/all-tests.json")
    if [ "$total_tests" = 0 ]; then
      echo "test-foreign-home.sh: nextest listed 0 tests for shard $LANGSPAN_TEST_SHARD" >&2
      exit 1
    fi
    # shellcheck disable=SC2086 # $skip is one flag or none
    plan=$(python3 -I -B "$policy_scripts/ci-shards.py" assign $skip --shard "$LANGSPAN_TEST_SHARD" \
      "$nextest_dir/all-tests.json")
    expected=$(printf '%s\n' "$plan" | sed -n 1p)
    filter=$(printf '%s\n' "$plan" | sed -n 2p)
    cargo nextest list "$@" -E "$filter" --message-format json >"$nextest_dir/shard-tests.json"
    selected=$(python3 -I -B "$policy_scripts/ci-shards.py" count "$nextest_dir/shard-tests.json")
    if [ "$selected" != "$expected" ]; then
      echo "test-foreign-home.sh: nextest selects $selected tests for shard $LANGSPAN_TEST_SHARD, but scripts/ci-shards.py assigned it $expected; its filterset doesn't mean what the script expects, so fix the script" >&2
      exit 1
    fi
    set -- "$@" -E "$filter"
    if [ -n "${LANGSPAN_TEST_THREADS:-}" ]; then
      set -- "$@" --test-threads="$LANGSPAN_TEST_THREADS"
    fi
    if [ "$expected" = 0 ]; then
      echo "test-foreign-home.sh: shard $LANGSPAN_TEST_SHARD has 0 assigned tests; all $total_tests selected tests run on other shards"
      exit 0
    fi
    ;;
esac

home=$(mktemp -d "${TMPDIR:-/tmp}/langspan-foreign-home.XXXXXX")
cleanup() {
  chmod -R u+w "$home" 2>/dev/null || true
  rm -rf "$home"
}
trap cleanup EXIT
trap 'exit 1' INT TERM
"${CARGO_TARGET_DIR:-target}/debug/langspan" install --home "$home" \
  --hosts claude-code,codex,cursor,antigravity --state-dir "$home/elsewhere" \
  --skill --apply >/dev/null
chmod -R a-w "$home"

foreign() {
  env -u CLAUDE_CONFIG_DIR -u CODEX_HOME -u GEMINI_CLI_HOME \
    -u LANGSPAN_STATE_DIR -u XDG_STATE_HOME -u XDG_CONFIG_HOME \
    -u CLAUDE_PROJECT_DIR \
    HOME="$home" "$@"
}
failures=${LANGSPAN_GATE_FAILURES:-}
named=
if [ "$stage" != archive ] && [ -n "$failures" ]; then
  out=$(mktemp "${TMPDIR:-/tmp}/langspan-nextest.XXXXXX")
  { foreign cargo nextest run "$@" 2>&1 && echo 0 >"$out.status" || echo $? >"$out.status"; } |
    tee "$out"
  status=$(cat "$out.status")
  if [ "$status" != 0 ]; then
    sh "$policy_scripts/gate-tests.sh" names "$out" >"$failures"
    if [ ! -s "$failures" ]; then
      rm -f "$out" "$out.status"
      exit "$status"
    fi
    named=yes
  fi
  rm -f "$out" "$out.status"
elif [ "$stage" != archive ]; then
  foreign cargo nextest run "$@"
fi
if [ "$stage" != shard ] && [ -z "${LANGSPAN_GATE_ONLY:-}" ]; then
  foreign cargo test --doc --workspace --locked
fi
if [ -n "$named" ]; then exit 86; fi
