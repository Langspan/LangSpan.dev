set -euo pipefail
base=$1
commit=$2
proof=$(git show "$base:scripts/green-sha.sh")
while true; do
  pending=false
  for workflow in check.yml windows.yml; do
    conclusion=$(gh run list --repo "$GH_REPO" --workflow "$workflow" --branch main \
      --event push --commit "$commit" --limit 1 --json conclusion --jq '.[0].conclusion // ""')
    case "$conclusion" in
      "") pending=true ;;
      success) ;;
      *) exit 1 ;;
    esac
  done
  if [ "$pending" = false ]; then
    green=$(bash -c "$proof" -- "$commit")
    case "$green" in
      true) exit 0 ;;
      false) ;;
      *) exit 1 ;;
    esac
  fi
  sleep 30
done
