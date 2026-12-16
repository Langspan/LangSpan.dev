#!/bin/bash
# SHARED-MINE-RACE base rate: same_file_edits, langspan_shared, N=5, seed 1, stand-in, RUNS times.
# Usage: race_batch.sh BINARY WORKTREE LABEL [RUNS=20]. One line per run, with the signature counts and the 1-minute load.
set -u
BIN=$(cd "$(dirname "$1")" && pwd)/$(basename "$1"); WT=$2; LABEL=$3; RUNS=${4:-20}
O=/Volumes/Data/claude-remote/lsd/tmp/cx/race-$LABEL-$(date +%H%M); mkdir -p "$O"; cd "$WT"
for r in $(seq 1 "$RUNS"); do
  d=$O/r$r; load=$(sysctl -n vm.loadavg | awk '{print $2}')
  python3 benchmarks/coordination/driver.py --agent standin --arm langspan_shared --family same_file_edits --sessions 5 --seed 1 --run --langspan "$BIN" --output "$d" > "$d.log" 2>&1
  amb=$(cat "$d"/runner/*/agent-s*.stdout 2>/dev/null | grep -c "could not tell whose")
  hm=$(cat "$d"/runner/*/agent-s*.stdout 2>/dev/null | grep -c "HEAD moved twice")
  fl=$(cat "$d"/runner/*/agent-s*.stdout 2>/dev/null | grep -c "GB free\|disk floor")
  python3 -c "import json;r=json.load(open('$d/record.json'));print('$LABEL r$r', r['integrated_tests'], r['tasks_accepted'], 'of 5', 'ambiguous=$amb head-moved=$hm floor=$fl load1=$load')" 2>/dev/null || echo "$LABEL r$r NO-RECORD load1=$load"
  python3 /Volumes/Data/claude-remote/lsd/bench/chaos/integrity.py "$d" | sed "s/^/$LABEL r$r   /"
done
