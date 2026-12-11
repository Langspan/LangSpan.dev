#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Write what a release adds to the tests (ADR 0058): golden stores and snapshots,
frozen event-type and wire-field lists, generated docs tables, and the release's
RELEASES row in tests/protocol.rs.

Usage: bash scripts/release-fixtures.sh [--check] VERSION
  VERSION  version being released (e.g. 0.10.0); HEAD must be tag vVERSION or a
           release PR commit whose .release-please-manifest.json names VERSION
  --check  at the tag, regenerate the frozen event-type and wire-field lists and
           fail if either differs from the committed files
EOF
}

case "${1:-}" in
  -h | --help) usage; exit 0 ;;
esac

check=
if [ "${1:-}" = --check ]; then check=1; shift; fi
[ $# -eq 1 ] || { echo "usage: $0 [--check] VERSION" >&2; exit 2; }
version=$1
root=$(git rev-parse --show-toplevel)
cd "$root"
if tag=$(git rev-parse --verify --quiet "v$version^{commit}"); then
  [ "$tag" = "$(git rev-parse HEAD)" ] || {
    echo "HEAD is not v$version: check out the release commit first" >&2
    exit 1
  }
  export RELEASE_REF=v$version
else
  [ -z "$check" ] || { echo "there is no tag v$version to check: run git fetch --tags" >&2; exit 1; }
  manifest=$(python3 -I -B -c 'import json; print(json.load(open(".release-please-manifest.json"))["."])')
  [ "$manifest" = "$version" ] || {
    echo "there is no tag v$version, and HEAD carries $manifest: check out the release pull request of $version, or run git fetch --tags" >&2
    exit 1
  }
  export RELEASE_REF=HEAD
fi
list=fixtures/event-types/$version.txt
fields=fixtures/wire-fields/$version.txt

write_lists() {
python3 -I -B - "$list" <<'EOF'
import glob, json, sys
types = sorted({json.load(open(path))["type"] for path in glob.glob("fixtures/*-event-v10.json")})
if not types:
    sys.exit("no fixtures/*-event-v10.json: run this in the repository root at the release tag")
with open(sys.argv[1], "x") as out:
    out.write("".join(f"{name}\n" for name in types))
EOF
bash scripts/gate-checks.sh wire-fields "$version"
}

if [ -n "$check" ]; then
  committed=$(mktemp -d)
  trap 'rm -rf "$committed"' EXIT
  for file in "$list" "$fields"; do
    [ -f "$file" ] || { echo "v$version holds no $file: run this without --check to write it" >&2; exit 1; }
    cp "$file" "$committed/$(basename "$(dirname "$file")")"
    rm "$file"
  done
  write_lists
  differs=
  for file in "$list" "$fields"; do
    kept=$committed/$(basename "$(dirname "$file")")
    if ! cmp -s "$kept" "$file"; then
      diff -u "$kept" "$file" >&2 || true
      differs=1
    fi
    cp "$kept" "$file"
  done
  [ -z "$differs" ] || {
    echo "v$version's frozen lists differ from the ones its code gives: the release pull request's fixtures were made from an older commit. Correct them in a pull request that says why (docs/development-process.md, Releases)" >&2
    exit 1
  }
  echo "v$version holds its frozen lists, and they match its code"
  exit 0
fi

[ ! -e "$list" ] || { echo "$list exists: frozen lists are never replaced" >&2; exit 1; }
export CARGO_TARGET_DIR=$root/target/golden-stores
bash scripts/golden-stores.sh "$version"
LANGSPAN_UPDATE_GOLDEN=1 cargo test --locked --test golden_stores \
  every_golden_store_replays_to_its_committed_state
write_lists
bash scripts/gate-checks.sh gen-docs
echo "wrote tests/fixtures/store-$version, $list and fixtures/wire-fields/$version.txt"

by_hand="add the $version row to RELEASES in tests/protocol.rs by hand, with the protocol version and a NAMED_ list of the capabilities its requests name"
cargo test --locked --test protocol write_the_release_row -- --ignored --exact || {
  echo "the $version row was not written: $by_hand" >&2
  exit 1
}
grep -qF "include_str!(\"../fixtures/event-types/$version.txt\")" tests/protocol.rs || {
  echo "v$version's tests/protocol.rs has no write_the_release_row: $by_hand" >&2
  exit 1
}
echo "added the $version row to RELEASES in tests/protocol.rs"
