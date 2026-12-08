#!/bin/sh
set -eu

usage() {
  cat <<'EOF'
Writes the Homebrew formula for one release to stdout.

Usage: render-formula.sh VERSION SHA256SUMS
  VERSION     release version without a leading v (e.g. 0.1.0)
  SHA256SUMS  the release's checksum file (check archives first with:
              gh attestation verify FILE -R Langspan/LangSpan.dev)
EOF
}

case "${1:-}" in
  -h | --help) usage; exit 0 ;;
esac
if [ "$#" -ne 2 ]; then
  usage >&2
  exit 2
fi
version=$1
sums=$2
template="$(dirname "$0")/langspan.rb.template"
script="s/@VERSION@/$version/g"
for target in aarch64-apple-darwin x86_64-apple-darwin \
  x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu; do
  file="langspan-v$version-$target.tar.gz"
  sum=$(awk -v f="$file" '$2 == f { print $1 }' "$sums")
  case $sum in
    [0-9a-f]*) [ ${#sum} -eq 64 ] || { echo "bad checksum for $file" >&2; exit 1; } ;;
    *) echo "no checksum for $file in $sums" >&2; exit 1 ;;
  esac
  script="$script;s/@SHA256_$target@/$sum/g"
done
sed -e "$script" -e '1,3d' "$template"
