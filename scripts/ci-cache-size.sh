#!/usr/bin/env bash
set -euo pipefail

: "${CACHE_PATHS:?set CACHE_PATHS to the cached paths, one per line}"
: "${LIMIT_MB:?set LIMIT_MB to the size limit in megabytes}"
: "${GITHUB_OUTPUT:?set GITHUB_OUTPUT to the step output file}"

total=0
while IFS= read -r path; do
  [ -n "$path" ] || continue
  case $path in "~/"*) path=$HOME/${path#"~/"} ;; esac
  if [ -e "$path" ]; then
    size=$(du -sm "$path" | cut -f1)
    echo "$size MB  $path"
    total=$((total + size))
  fi
done <<< "$CACHE_PATHS"

if [ "$total" -le "$LIMIT_MB" ]; then
  echo "build cache: $total MB, within the $LIMIT_MB MB limit; saving it"
  echo "save=true" >> "$GITHUB_OUTPUT"
else
  echo "::warning title=Build cache not saved::$total MB is over the $LIMIT_MB MB limit, so this run saves no cache and later runs build from what main last saved. Find what grew in the sizes above, then prune it in check.yml or raise LIMIT_MB."
  echo "save=false" >> "$GITHUB_OUTPUT"
fi
