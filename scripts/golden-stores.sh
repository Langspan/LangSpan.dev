#!/usr/bin/env bash
# Write the golden stores of one release (ADR 0015): run that release's own
# two-developer demonstration with that release's own build, and keep each
# coordinator's state file, compacted with VACUUM INTO.
#
# Usage: bash scripts/golden-stores.sh VERSION [BINARY]
#   VERSION  a released version, such as 0.4.0; its tag is vVERSION.
#   BINARY   `langspan` built from that tag with its lockfile. Without it, the
#            script builds one: the tag's tree (git archive, so the checkout
#            is not touched) with `cargo build --locked`, run in that tree
#            so its own rust-toolchain.toml applies. A debug build writes
#            the same stores (what differs is test switches the
#            demonstration never sets) in a quarter of a release build's
#            time. The builds share target/golden-stores/ to reuse compiled
#            dependencies, with release-fixtures.sh's tests too.
#
# RELEASE_REF, when set, names the commit to build and take the
# demonstration from instead of the tag: scripts/release-fixtures.sh sets it
# to HEAD on the release pull request, before the tag exists (ADR 0058).
#
# Writes tests/fixtures/store-VERSION/alice.sqlite3 and bob.sqlite3, run from
# anywhere in the repository. An existing directory is never replaced. Then
# write each store's state snapshot: run `tests/golden_stores.rs` with
# LANGSPAN_UPDATE_GOLDEN=1 and review the new `<store>.state.json` files.
set -euo pipefail

[ $# -eq 1 ] || [ $# -eq 2 ] || { echo "usage: $0 VERSION [BINARY]" >&2; exit 2; }
version=$1
ref=${RELEASE_REF:-v$version}
command -v sqlite3 >/dev/null || { echo "sqlite3 is needed to compact the stores (VACUUM INTO)" >&2; exit 1; }
root=$(git rev-parse --show-toplevel)
out=$root/tests/fixtures/store-$version
[ ! -e "$out" ] || { echo "tests/fixtures/store-$version exists: golden stores are never replaced" >&2; exit 1; }

work=$(mktemp -d /tmp/ls-golden.XXXXXX)
trap 'rm -rf "$work"' EXIT
mkdir "$work/stores"

if [ $# -eq 2 ]; then
  binary=$2
else
  git -C "$root" rev-parse --verify --quiet "$ref^{commit}" >/dev/null || {
    echo "there is no commit $ref: run git fetch --tags, or name a released version" >&2
    exit 1
  }
  mkdir "$work/src"
  git -C "$root" archive "$ref" | tar -x -C "$work/src"
  echo "building langspan from $ref" >&2
  (cd "$work/src" && CARGO_TARGET_DIR=$root/target/golden-stores \
    cargo build --locked --bin langspan) > "$work/build.log" 2>&1 || {
    tail -n 40 "$work/build.log" >&2
    echo "building $ref failed; no stores written" >&2
    exit 1
  }
  binary=$root/target/golden-stores/debug/langspan
fi
[ -x "$binary" ] || { echo "$binary is not an executable: build release $version first" >&2; exit 1; }
reported=$("$binary" --version)
case "$reported" in
  *" $version" | *" $version "*) ;;
  *) echo "$binary reports \"$reported\", not $version: build it from $ref" >&2; exit 1 ;;
esac

# The release's demonstration as tagged, with one addition: once its cleanup
# has stopped the coordinators, and before it removes their directories,
# each state file is compacted into the work directory.
git -C "$root" show "$ref:scripts/demo-two-developers.sh" > "$work/demo.sh"
awk -v keep="$work/stores" '
  { print }
  !done && /^  for pid in "\$\{PIDS\[@\]:-\}"; do kill/ {
    print "  for state in \"$BASE\"/*-state/state.sqlite3; do"
    print "    [ -f \"$state\" ] || continue"
    print "    who=$(basename \"$(dirname \"$state\")\")"
    print "    sqlite3 \"$state\" \"VACUUM INTO '\''" keep "/${who%-state}.sqlite3'\''\" || true"
    print "  done"
    done = 1
  }
  END { if (!done) exit 1 }
' "$work/demo.sh" > "$work/demo-keep.sh" || {
  echo "the demonstration of v$version has no cleanup to keep its stores from" >&2
  exit 1
}

LANGSPAN=$binary bash "$work/demo-keep.sh" > "$work/demo.log" 2>&1 || {
  tail -n 40 "$work/demo.log" >&2
  echo "the demonstration of v$version failed; no stores written" >&2
  exit 1
}
for who in alice bob; do
  [ -s "$work/stores/$who.sqlite3" ] || { echo "the demonstration left no $who store" >&2; exit 1; }
done
mkdir "$out"
cp "$work/stores/alice.sqlite3" "$work/stores/bob.sqlite3" "$out/"
echo "wrote tests/fixtures/store-$version: alice.sqlite3, bob.sqlite3 ($reported)"
