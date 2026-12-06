#!/bin/sh
set -eu
variation=$(cd "$(dirname "$0")" && pwd)
ref=${1:?provide the reviewed LangSpan.dev revision}
trial=$(mktemp -d)
trap 'rm -rf "$trial"' EXIT
git show "$ref:.github/workflows/check.yml" > "$trial/upstream"
sh "$variation/reseed.sh" "$ref" "$trial/candidate"
verify() {
    python3 -I -B "$variation/verify.py" "$trial/upstream" "$1"
}
reject() {
    if verify "$1"; then
        echo "unexpectedly accepted $1" >&2
        exit 1
    fi
}
verify "$trial/candidate"
reject "$trial/upstream"
sed '/if: runner.environment == /d' "$trial/candidate" > "$trial/unguarded"
reject "$trial/unguarded"
sed 's/^    timeout-minutes: 15$/    timeout-minutes: 16/' "$trial/candidate" > "$trial/drift"
reject "$trial/drift"
mkdir "$trial/broken"
cp "$variation/reseed.sh" "$variation/verify.py" "$trial/broken/"
sed 's/ outputs:$/ missing-outputs:/' "$variation/check-yml.patch" > "$trial/broken/check-yml.patch"
if sh "$trial/broken/reseed.sh" "$ref" "$trial/invalid"; then
    echo 'reseed accepted a patch with missing context' >&2
    exit 1
fi
test ! -e "$trial/invalid"
echo '5 checks passed: patched reseed accepted, plain copy, unguarded cleanup, timeout change and inapplicable patch rejected'
