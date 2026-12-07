set -eu

revision=45996ed1f6d02564a971a2fa1b5860e934307cf7
git init -q "$1"
git -C "$1" fetch -q --depth=1 --no-tags https://github.com/googleapis/release-please-action.git "$revision"
git -C "$1" checkout -q --detach "$revision"
git -C "$1" apply --index "$PWD/.github/release-please/references.patch"
