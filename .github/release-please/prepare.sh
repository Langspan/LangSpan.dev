set -eu

patch="$PWD/.github/release-please/references.patch"
cd "$1"
sha256sum -c - <<'SHA256'
4fa35877a1c166013f0ecd7add1e6cf63ab44cf9082523dc96ce39212ae6a574  dist/index.js
87b17ec541bcadb6771923f323c63b87ea436106578f37565b73e6afad904021  dist/commit1.hbs
SHA256
git apply --index "$patch"
