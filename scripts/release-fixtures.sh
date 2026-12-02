#!/usr/bin/env bash
# Write what a release adds to the tests (issue #566, ADR 0058): its golden
# stores and their state snapshots (ADR 0015), and its frozen event-type
# list with the generated table that names it. The release workflow runs it
# on the release pull request, before the tag exists, and pushes the result
# to that pull request, so the commit that bumps the version, and the tag,
# hold them. It can be run by hand the same way, or at a tag that lacks them.
#
# Usage: bash scripts/release-fixtures.sh [--check] VERSION
#   VERSION  the version being released, such as 0.10.0. HEAD must be its
#            tag vVERSION, or, before the tag exists, a commit whose
#            .release-please-manifest.json names VERSION: the release pull
#            request. The fixtures are made from HEAD's committed tree.
#   --check  at the tag, write the frozen event-type list and wire-field list
#            again and fail if either differs from the one the tag holds,
#            which happens when the release pull request's fixtures were
#            made from an older commit than the one that merged. The
#            committed lists are left as they were.
#
# Writes tests/fixtures/store-VERSION/, fixtures/event-types/VERSION.txt and
# fixtures/wire-fields/VERSION.txt (issue #412),
# rewrites the generated docs tables, and last adds the release's row to
# RELEASES in tests/protocol.rs (issues #590, #662): its version, protocol
# version and frozen list, and the newest row's capability list, or a new
# NAMED_ list before RELEASES when the release names other capabilities.
# If the row cannot be written it fails saying why, with everything else
# written, and the row is added by hand.
set -euo pipefail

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
# The sorted `type` of each event vector, one per line.
python3 -I -B - "$list" <<'EOF'
import glob, json, sys
types = sorted({json.load(open(path))["type"] for path in glob.glob("fixtures/*-event-v10.json")})
if not types:
    sys.exit("no fixtures/*-event-v10.json: run this in the repository root at the release tag")
with open(sys.argv[1], "x") as out:
    out.write("".join(f"{name}\n" for name in types))
EOF
python3 -I -B scripts/wire-fields.py "$version"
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
python3 -I -B scripts/gen-docs.py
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
