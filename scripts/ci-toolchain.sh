#!/usr/bin/env bash
set -euo pipefail
log="$RUNNER_TEMP/toolchain.log"
ended="$RUNNER_TEMP/toolchain.ended"
case "${1-}" in
  start)
    rm -f "$ended"
    # shellcheck disable=SC2016 # the inner shell expands these
    nohup bash -c '
      code=0
      { rustup --version && rustup toolchain install && rustc --version; } || code=$?
      echo "$code" > "$1.new"
      mv "$1.new" "$1"
    ' toolchain "$ended" > "$log" 2>&1 < /dev/null &
    ;;
  wait)
    [ -e "$log" ] || { echo "::error::no toolchain install was started"; exit 1; }
    for ((tries = 0; tries < 1200; tries++)); do
      [ ! -e "$ended" ] || break
      sleep 0.25
    done
    cat "$log"
    [ -e "$ended" ] || { echo "::error::the toolchain was not installed within five minutes"; exit 1; }
    code=$(cat "$ended")
    [ "$code" = 0 ] || echo "::error::the toolchain install failed ($code)"
    exit "$code"
    ;;
  *)
    echo "usage: ci-toolchain.sh start|wait" >&2
    exit 2
    ;;
esac
