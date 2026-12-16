#!/bin/bash
# K1 families on the langspan arm (stand-in), N 2/5, seeds 1-2: result, integrity, PreToolUse wait p50/max.
# Usage: k1_latency.sh BINARY WORKTREE LABEL
set -u
BIN=$(cd "$(dirname "$1")" && pwd)/$(basename "$1"); WT=$2; LABEL=$3; O=/Volumes/Data/claude-remote/lsd/tmp/cx/k1lat-$LABEL-$(date +%H%M); mkdir -p "$O"; cd "$WT"
for fam in private_decision discovered_change; do for n in 2 5; do for s in 1 2; do t=$fam-n$n-s$s; d=$O/$t
  python3 benchmarks/coordination/driver.py --agent standin --arm langspan --family $fam --sessions $n --seed $s --run --langspan "$BIN" --output "$d" > "$d.log" 2>&1
  r=$(python3 -c "import json;r=json.load(open('$d/record.json'));print(r['integrated_tests'], r['tasks_accepted'])" 2>/dev/null || echo NO-RECORD)
  echo "$LABEL $t $r $(python3 /Volumes/Data/claude-remote/lsd/bench/chaos/integrity.py "$d" | tr '\n' ' ')"
done; done; done
echo "dir $O"
