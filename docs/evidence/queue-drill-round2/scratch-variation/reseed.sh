#!/bin/sh
set -eu
source_ref=${1:?provide the reviewed LangSpan.dev revision}
output=${2:?provide the scratch workflow output path}
variation=$(cd "$(dirname "$0")" && pwd)
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
workflow=.github/workflows/check.yml
git show "$source_ref:$workflow" > "$stage/upstream"
mkdir -p "$stage/.github/workflows"
cp "$stage/upstream" "$stage/$workflow"
patch -s -f -F 0 "$stage/$workflow" < "$variation/check-yml.patch"
python3 -I -B "$variation/verify.py" "$stage/upstream" "$stage/$workflow"
cp "$stage/$workflow" "$output"
