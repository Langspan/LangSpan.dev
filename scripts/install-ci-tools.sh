#!/usr/bin/env bash
set -euo pipefail

dir=${1:?usage: install-ci-tools.sh DIR [TOOL...]}
shift
deny=0.22.1
machete=0.10.1
audit=0.23.0
nextest=0.9.152

tools=" ${*:-cargo-deny cargo-machete cargo-audit cargo-nextest} "
for tool in $tools; do
  case $tool in
    cargo-deny | cargo-machete | cargo-audit | cargo-nextest) ;;
    *)
      echo "install-ci-tools.sh: no tool $tool; choose from cargo-deny cargo-machete cargo-audit cargo-nextest" >&2
      exit 2
      ;;
  esac
done
wanted() { [[ $tools == *" $1 "* ]]; }

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64)
    target=x86_64-unknown-linux-musl
    deny_sha=13f7e825e9cb811c2f8de63f29b0f45851dfb53004029f0f2501af524728364d
    machete_sha=785d381985140ffa172246d82089adeb7f2eb9c774d961c48f77a4494023afb5
    nextest_target=x86_64-unknown-linux-gnu
    nextest_sha=d039b43c3e0958441b6ad0a39c8884d018b3d2e8fb9928f209074b1100b5e17a
    check() { sha256sum -c -; }
    ;;
  Darwin-arm64)
    target=aarch64-apple-darwin
    deny_sha=2afa2d672d2b2ee012835528d0c2acb73693ee973a8dc377db0e09d7d8dee9a2
    machete_sha=0659860970e26179d730d1a2e99fc6513e41fea122ad5451d7ae43234fc1ebab
    nextest_target=universal-apple-darwin
    nextest_sha=2fadf57df4243e691f088ee3bff4f4ab9af16da0c95a1db84b5cb1685e098a76
    check() { shasum -a 256 -c -; }
    ;;
  *)
    echo "no pinned binaries for $(uname -s)-$(uname -m); install with" >&2
    echo "  cargo install --locked cargo-deny --version $deny" >&2
    echo "  cargo install --locked cargo-machete --version $machete" >&2
    echo "  cargo install --locked cargo-nextest --version $nextest" >&2
    exit 1
    ;;
esac

mkdir -p "$dir"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

fetch() {
  local name=$1 url=$2 asset=$3 sha=$4 path=${5:-${3%.tar.gz}/$1}
  curl --proto '=https' --tlsv1.2 -fsSL --retry 3 -o "$work/$asset" "$url/$asset"
  (cd "$work" && printf '%s  %s\n' "$sha" "$asset" | check)
  tar -xzf "$work/$asset" -C "$work"
  install -m 0755 "$work/$path" "$dir/$name"
}

if wanted cargo-deny; then
  fetch cargo-deny "https://github.com/EmbarkStudios/cargo-deny/releases/download/$deny" \
    "cargo-deny-$deny-$target.tar.gz" "$deny_sha"
  "$dir/cargo-deny" --version
fi
if wanted cargo-machete; then
  fetch cargo-machete "https://github.com/bnjbvr/cargo-machete/releases/download/v$machete" \
    "cargo-machete-v$machete-$target.tar.gz" "$machete_sha"
  "$dir/cargo-machete" --version
fi
if wanted cargo-nextest; then
  fetch cargo-nextest "https://github.com/nextest-rs/nextest/releases/download/cargo-nextest-$nextest" \
    "cargo-nextest-$nextest-$nextest_target.tar.gz" "$nextest_sha" cargo-nextest
  "$dir/cargo-nextest" nextest --version
fi

build() {
  local name=$1 version=$2
  case "$("$dir/$name" "${name#cargo-}" --version 2>/dev/null | head -n 1 || true)" in
    *" $version" | *" $version "*)
      echo "$name $version is already in $dir"
      ;;
    *)
      cargo install --locked --root "$work/$name" --version "$version" "$name"
      install -m 0755 "$work/$name/bin/$name" "$dir/$name"
      ;;
  esac
  "$dir/$name" "${name#cargo-}" --version
}

if wanted cargo-audit; then build cargo-audit "$audit"; fi
