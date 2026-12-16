#!/bin/bash
# Full langspan_shared matrix (7 families, N 2/5/10, seeds 1-2) with integrity and PreToolUse waits per trial,
# plus any refusal text agents saw. Usage: shared_matrix.sh BINARY WORKTREE LABEL
set -u
BIN=$(cd "$(dirname "$1")" && pwd)/$(basename "$1"); WT=$2; LABEL=$3; O=/Volumes/Data/claude-remote/lsd/tmp/cx/shm-$LABEL-$(date +%H%M); cd "$WT"
for fam in rename_vs_new_caller contradictory_defaults discovered_change push_contention duplicate_pickup same_file_edits private_decision; do
  python3 benchmarks/coordination/matrix.py run --agent standin --families $fam --sessions 2 5 10 --seeds 1 2 --arms langspan_shared --langspan "$BIN" --output "$O/$fam" > "$O-$fam.log" 2>&1
  for p in $(find "$O/$fam" -maxdepth 3 -name plan.json); do t=$(dirname "$p")
    r=$(python3 -c "import json;r=json.load(open('$t/record.json'));print(r['integrated_tests'], r['tasks_accepted'])" 2>/dev/null || echo NO-RECORD)
    echo "$LABEL $(basename $t) $r $(python3 /Volumes/Data/claude-remote/lsd/bench/chaos/integrity.py "$t" | grep -v '^    ' | tr '\n' ' ')"
    python3 /Volumes/Data/claude-remote/lsd/bench/chaos/refusals.py "$t" | sed "s/^/$LABEL   /"
  done
done
echo "dir $O"
