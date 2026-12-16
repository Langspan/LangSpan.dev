# Concurrent writes to one file in a shared checkout, 16 December 2026

Stand-in agent runs on the Mac mini, kept so the evidence isn't lost. This is
not a published benchmark claim: the stand-in is a scripted agent, and the
samples are small.

## Results

| Commit | What it showed | Evidence |
| --- | --- | --- |
| 412b4e68 | `same_file_edits` N=5 s1, 20 runs: 19 passed. In the failing run, two sessions were admitted to edit `shelf/labels.py` 1 ms apart. Their edit windows overlapped by 154 ms and the file was corrupted (a torn docstring line). `commit --mine` then correctly refused, because each line mixed both sessions' bytes. Two writers were admitted together to one file in 18 of the 20 runs; the earlier commits checked showed the same. | `results/race-412b4e68*.txt`, `.out` |
| bf8ca5be (#1662) | One in-flight write per file. Race batch: 20/20 passed and intact. A held write is refused once as stale and the agent re-reads it. Shared matrix: 40/42 passed, 42/42 intact. `contradictory_defaults` N=10 failed (8/10, 4/10), because a held writer was refused again for each peer write that landed first. The stand-in retries once, so 8 refusals were never recovered. | `results/race-bf8ca5be.out`, `results/shm-bf8ca5be-integrity.txt` |
| 65c68538 (#1669) | A released write that doesn't overlap the intervening change is admitted without a refusal. Race batch: 20/20 passed and intact. Shared matrix: 42/42 passed and intact. `contradictory_defaults` N=10 at 10/10 on both seeds. Every stale refusal was recovered. All refusal text was plain words. | `results/race-65c68538.out`, `results/shm-65c68538-integrity.txt`, `results/fix-65c68538.out` |

K1 latency (langspan arm, separate worktrees): the PreToolUse wait was
unchanged by the lock, with p50 29–43 ms before and 32–41 ms after
(`results/k1_latency.log`).

## Checks

- `integrity.py TRIAL`: rebuilds each changed file from the original fixture
  plus every successful Edit or Write in the agents' transcripts, applied in
  PostToolUse order, and compares it with the shared checkout. A torn or lost
  write fails it. It flags the corrupted 412b4e68 run and passes the others.
- `stale_recovery.py TRIAL...`: for each `denied_stale` refusal, checks
  whether the same session was later admitted on that file.
- `refusals.py TRIAL`: prints the text agents were shown when a write was held
  or refused, and flags raw JSON.
- `race_timeline.py TRIAL`: per-session edit windows, their overlap, and
  the order of the `commit --mine` calls.
- `race_batch.sh`, `shared_matrix.sh`, `k1_latency.sh` and `fix_verify.sh`
  run the batches. They expect the mini's directory layout.

The raw trial directories stay on the mini under `lsd/tmp/cx/`
(`race-412b4e68-0445`, `race-bf8ca5be-0721`, `shm-bf8ca5be-0723`,
`race-65c68538-1011`, `shm-65c68538-1013`). The binaries are archived by
SHA-256 prefix in `bench/evidence-bins/`.
