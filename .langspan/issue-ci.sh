set -euo pipefail
base=$1
commit=$2
proof=$(git show "$base:scripts/green-sha.sh")
while true; do
  conclusion=$(gh run list --repo "$GH_REPO" --workflow check.yml --branch main \
    --event push --commit "$commit" --limit 1 --json conclusion --jq '.[0].conclusion // ""')
  case "$conclusion" in
    "") ;;
    success)
      green=$(bash -c "$proof" -- "$commit")
      case "$green" in
        true) exit 0 ;;
        false) ;;
        *) exit 1 ;;
      esac
      ;;
    *) exit 1 ;;
  esac
  sleep 30
done
