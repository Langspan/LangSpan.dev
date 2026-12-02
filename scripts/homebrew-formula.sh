#!/bin/sh
# Print the Homebrew formula for a published release (issue #84). The release
# workflow writes it to Formula/langspan.rb in Langspan/homebrew-tap after the
# release is published and verified; it can be run by hand the same way.
#
# Usage: sh scripts/homebrew-formula.sh TAG SHA256SUMS
#   TAG         the release tag, such as v0.16.2
#   SHA256SUMS  that release's SHA256SUMS file, already checked against its
#               provenance attestation
#
# The formula installs the prebuilt archive for the machine's platform. It
# fails without printing anything when SHA256SUMS lacks one of the four
# archives or holds a malformed checksum for one.
set -eu

[ $# -eq 2 ] || { echo "usage: $0 TAG SHA256SUMS" >&2; exit 2; }
tag=$1
sums=$2
case $tag in
  v[0-9]*.[0-9]*.[0-9]*) ;;
  *) echo "'$tag' is not a release tag such as v0.16.2" >&2; exit 2 ;;
esac
case ${tag#v} in
  *[!0-9.]*) echo "'$tag' is not a release tag such as v0.16.2" >&2; exit 2 ;;
esac
[ -r "$sums" ] || { echo "cannot read $sums: download the release's SHA256SUMS first" >&2; exit 1; }

url=https://github.com/Langspan/LangSpan.dev/releases/download/$tag

# The checksum of one target's archive, or a failure naming what is missing.
sha() {
  archive="langspan-$tag-$1.tar.gz"
  value=$(awk -v a="$archive" '$2 == a { print $1 }' "$sums")
  case $value in
    *[!0-9a-f]* | "")
      echo "$sums has no SHA-256 for $archive: is it the $tag release's file?" >&2
      return 1
      ;;
  esac
  [ ${#value} -eq 64 ] || { echo "$sums holds a malformed SHA-256 for $archive" >&2; return 1; }
  printf '%s\n' "$value"
}

mac_arm=$(sha aarch64-apple-darwin)
mac_intel=$(sha x86_64-apple-darwin)
linux_arm=$(sha aarch64-unknown-linux-gnu)
linux_intel=$(sha x86_64-unknown-linux-gnu)

cat <<EOF
# Written for each release by scripts/homebrew-formula.sh in
# Langspan/LangSpan.dev; edit that script, not this file.
class Langspan < Formula
  desc "Coordination layer for coding agents working on one feature in parallel"
  homepage "https://langspan.dev"
  license "Apache-2.0"

  on_macos do
    on_arm do
      url "$url/langspan-$tag-aarch64-apple-darwin.tar.gz"
      sha256 "$mac_arm"
    end
    on_intel do
      url "$url/langspan-$tag-x86_64-apple-darwin.tar.gz"
      sha256 "$mac_intel"
    end
  end

  on_linux do
    on_arm do
      url "$url/langspan-$tag-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "$linux_arm"
    end
    on_intel do
      url "$url/langspan-$tag-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "$linux_intel"
    end
  end

  def install
    bin.install "langspan"
  end

  def caveats
    "To connect your coding agents, run: langspan"
  end

  test do
    assert_equal "langspan #{version}", shell_output("#{bin}/langspan --version").strip
  end
end
EOF
