#!/bin/sh
set -eu
[ "$#" -eq 1 ] || exit 64
case "$1" in
    probe|slot) ;;
    *) exit 64 ;;
esac
base=/Library/Crew1325
native_path="$base/tools:/usr/bin:/bin:/usr/sbin:/sbin"
cd "$base/harness"
umask 077
exec /usr/bin/env -i HOME="$HOME" USER=crew1325 LOGNAME=crew1325 TERM="${TERM:-xterm-256color}" \
    TMPDIR="$(/usr/bin/getconf DARWIN_USER_TEMP_DIR)" PATH="$native_path" \
    GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=safe.directory GIT_CONFIG_VALUE_0="$PWD" GIT_OPTIONAL_LOCKS=0 \
    "$base/tools/python3" -EsB benchmarks/coordination/crew1325/participant.py "$1" "$base/langspan" "$native_path"
