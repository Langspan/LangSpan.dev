#!/bin/bash
# Verify a write-serialization fix SHA: own worktree + target, archived binary, 20-run race batch,
# full langspan_shared matrix, integrity, stale-refusal recovery, refusal text. Usage: fix_verify.sh SHA
set -u
SHA=$1; S=${SHA:0:8}; B=/Volumes/Data/claude-remote/lsd; C=$B/bench/chaos; W=$B/wt/repro-$SHA
export PATH=$HOME/.rustup/toolchains/1.100.0-aarch64-apple-darwin/bin:$PATH
git -C $B/wt/main-sync fetch -q origin
[ -d $W ] || git -C $B/wt/main-sync worktree add -q --detach $W $SHA
CARGO_TARGET_DIR=$B/tmp/repro-target-$S CARGO_BUILD_JOBS=6 cargo build -q --release --locked -p langspan --bin langspan --manifest-path $W/Cargo.toml 2>&1 | grep -v -i "objcopy\|libLLVM\|Reason: tried" 
cp $B/tmp/repro-target-$S/release/langspan $C/bin/langspan-$S && cp $C/bin/langspan-$S $B/bench/evidence-bins/
echo "$(date -u +%FT%TZ) $S binary sha256 $(shasum -a 256 $C/bin/langspan-$S | cut -c1-8) archived"
bash $C/race_batch.sh $C/bin/langspan-$S $W $S 20 > $C/race-$S.out 2>&1
RB=$(ls -td $B/tmp/cx/race-$S-* | head -1)
echo "race batch: $(grep -c ' passed 5 of 5' $C/race-$S.out)/20 passed, $(grep -c 'integrity ok' $C/race-$S.out)/20 intact  dir $RB"
python3 $C/stale_recovery.py $RB/r* | tail -1 | sed 's/^/race batch /'
bash $C/shared_matrix.sh $C/bin/langspan-$S $W $S > $C/shm-$S.out 2>&1
O=$(tail -1 $C/shm-$S.out | cut -d' ' -f2)
for p in $(find $O -maxdepth 3 -name plan.json | sort); do t=$(dirname $p); grep -q '"arm": "langspan_shared"' $p || continue
  echo "$(basename $t) $(python3 -c "import json;r=json.load(open('$t/record.json'));print(r['integrated_tests'], r['tasks_accepted'])") | $(python3 $C/integrity.py $t | grep -v '^    ' | tr '\n' ' ')"
done > $C/shm-$S-integrity.txt
echo "matrix: $(grep -c ' passed ' $C/shm-$S-integrity.txt)/$(wc -l < $C/shm-$S-integrity.txt) passed, $(grep -c 'integrity ok' $C/shm-$S-integrity.txt) intact  dir $O"
grep contradictory_defaults-n10 $C/shm-$S-integrity.txt | cut -d'|' -f1
python3 $C/stale_recovery.py $(find $O -maxdepth 2 -type d -name '*-langspan_shared') | sed 's/\/Volumes[^)]*work\/trunk\///g'
grep "refusal:" $C/shm-$S.out | sed 's/session claude-code\.[0-9a-f-]*/session …/' | cut -c1-140 | sort | uniq -c
grep -c RAW-JSON $C/shm-$S.out | sed 's/^/raw-json refusals: /'
