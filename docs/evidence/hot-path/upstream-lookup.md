# Check the upstream branch once per prompt

At b65d3f87, a prompt on an ordinary local main branch runs Git five times to establish that its target is already at HEAD. On this Mac, disjoint clocks around the upstream check accounted for 1,151.69 of 2,280.05 ms across 24 warm prompts and 891.71 of 1,556.85 ms across 16 first prompts after restart. This includes spawning Git, waiting and collecting its output. Removing this entire section while keeping every other cost fixed would give at most 2.02× and 2.34× in these samples.

Commit fb9c7a88 reads HEAD and the three candidate refs together. If upstream differs, the merge base supplies both the ancestry answer and the commit used for the diff. Per-ref resolution still handles a failed listing or a target that cannot be compared. The first version retained every old probe on differing tips. Its divergent-branch median rose from 36.52 to 39.99 ms in 32 pairs, so that version stayed out of the product.

## End-to-end results

Both binaries used the frozen b65d3f87 tree. Only the product patch from fb9c7a88 was applied to the candidate. The two release builds used rustc 1.100.0 on Apple silicon with line tables and incremental compilation off. The fixture had 20,000 tracked files, 300 dirty files and 20 active peer grants. The timer includes spawning the CLI, consuming its complete response and process exit. The host ran other work and its disk caches were uncontrolled.

| Prompt workload | Baseline median | Candidate median | Speedup | Samples |
| --- | ---: | ---: | ---: | --- |
| Frozen warm fixture | 30.49 ms | 19.07 ms | 1.60× | 100 pairs in two reversed blocks |
| First prompt after restart | 37.52 ms | 17.36 ms | 2.16× | 8 old/old and 8 new/new on the same restored seed |
| Local target equals HEAD | 32.96 ms | 18.14 ms | 1.82× | 32 pairs on one coordinator |
| Remote target is an ancestor | 25.78 ms | 23.46 ms | 1.10× | 32 pairs |
| Remote and local histories diverged | 38.26 ms | 34.48 ms | 1.11× | 32 pairs |
| Equal tips with 4,096 additional packed refs and detached HEAD | 25.81 ms | 18.26 ms | 1.41× | 32 pairs |

All 228 warm pairs returned byte-identical stdout, stderr and exit codes. Each arm held the same 20 grants before and after each request. All 32 first prompts across the four client/server combinations returned successfully after restart, with zero surviving old grants. A separate five-run Hyperfine series in each block recorded medians of 33.68 and 30.90 ms for the baseline and 16.44 and 18.15 ms for the candidate. Absolute timings from other runs on this host vary considerably. The records retain the sample times, load, responses and Hyperfine exit codes. [Measurements](data/upstream-prompts.jsonl)

## What the ancestry check establishes

For a fixed finite commit DAG with readable objects, a target is an ancestor of HEAD exactly when Git's selected merge base equals that target. If the target is an ancestor, every common ancestor precedes it, so the target is the unique best common ancestor. In the reverse direction a returned merge base is a common ancestor, which suffices. The equivalence holds for every choice among multiple best bases. Disconnected histories have no merge base. This is a graph argument about one observation. Refs can move before a subsequent edit or push.

Git 2.56.0 agreed with an independent transitive closure for all 121 ordered pairs in the recorded eleven-commit DAG. It reached 37 ancestor pairs, 32 disconnected pairs and eight pairs with multiple best bases. The seven real hook tests exercised competing ref priorities, detached HEAD, packed refs, a non-commit, an annotated tag, a disconnected history, once-only delivery and changed code. These checks cover no crash or scheduling guarantee. Git harness benchmarks/hot-path/upstream-dag.py at commit 06106ce2 and [hook integration tests](../../../tests/main_moved.rs)

## Reproduce

Use two disposable checkouts of b65d3f87. Build the first unchanged. In the second, replace only src/hook/main_moved.rs with Git blob 36de12b4661c4a2bd039447325394679df5a5d10 from the tested change. Build both with cargo build --release --locked --bin langspan and identical profile settings. Set OLD and NEW to their absolute binary paths. From this checkout, point SCRATCH at a new short private directory on the build volume. The drivers can also take the existing synthetic Git bundle through --bundle. Each driver checks the fixture's tree. The small DAG test needs only Git and Python. The four Python drivers were removed later; restore them with `git checkout 06106ce2 -- benchmarks/hot-path` before running them.

```sh
mkdir -p -m 700 "$SCRATCH/home" "$SCRATCH/tmp"
python3 -I -B benchmarks/hot-path/prompt_pairs.py --baseline "$OLD" --candidate "$NEW" --base "$SCRATCH" --output "$SCRATCH/pairs"
python3 -I -B benchmarks/hot-path/matched_restart.py --base "$SCRATCH" --output "$SCRATCH/restarts" --binaries "$SCRATCH/pairs/binaries.json"
python3 -I -B benchmarks/hot-path/ref_workloads.py --base "$SCRATCH" --output "$SCRATCH/refs" --binaries "$SCRATCH/pairs/binaries.json"
python3 -I -B benchmarks/hot-path/upstream-dag.py "$SCRATCH"
cargo test --locked --test main_moved
```
