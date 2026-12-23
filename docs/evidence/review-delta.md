# Two reviewers tried the local review comparison

LangSpan removed `langspan review` on 23 December 2026. This page keeps the record of the trial.

On December 3, 2026 two Codex reviewers independently examined the final two changes in [pull request #1066](https://github.com/Langspan/LangSpan.dev/pull/1066). Both knew a rollback had occurred. Neither had reviewed this diff. Each had a three-minute limit, an empty private state directory and the same handoff question about whether the empty-batch assertions established correct delivery through a real hook lifecycle. Each could use Git to inspect the source. They worked separately and sent their findings to the coordinator.

With the candidate objects available locally, run the following command in the repository. Set `review_state` to a new owner-only directory. The comparison reads the two retained revisions directly.

```sh
LANGSPAN_AUTOSTART=off langspan --state-dir "$review_state" review \
  --since 808d54b4da45c6d8a38ab16d9e8f86d627c0b4b5 \
  --to bdb86127ca0bee7d57b3b55e16bae0b1a87a3bce
```

Both reviewers identified the four assertion rewrites in `tests/hook_batch.rs`, the later documentation change, and the absence of accessible check records in their fresh state directories. Git confirmed that the rewrites preserved the four expected Boolean values. Both independently found one coverage gap in common. The prompt test checked first output and a separate write, leaving the identity of the acknowledged message and duplicate delivery on the next prompt unverified. The second reviewer also distinguished direct replay of batch commands from a replay through the hook.

| Observation | Reviewer A | Reviewer B |
| --- | ---: | ---: |
| Seconds from first command to first reported evidence concern | 8 | 7 |
| Seconds to report the delivery coverage gap | about 55 | at most 31 |
| Previously handed-off empty-assertion concern raised again | 1 | 0 |

Times are self-reported elapsed seconds, including inspection with Git. The handoff itself directed attention to delivery. Neither reviewer ran the historical application or claimed a production root cause. The same coverage finding appeared in both reports. After both reports were in, we checked one regression selected from the [failed Linux run](https://github.com/Langspan/LangSpan.dev/actions/runs/47124744300) against the actual reviewed head. With a paused coordinator, the hook classified its I/O deadline as `unavailable` where the contract required `timeout`. Neither reviewer named this failure: one independently reproduced defect missed by each. The selection was retrospective. This count cannot estimate overall defect recall.

To repeat the check on `bdb86127`, run `cargo test --locked --test spool an_entry_is_tried_three_times_at_most_and_each_try_is_counted_before_sending`. On macOS the first local attempt timed out during setup before reaching the paused-coordinator assertion. A second invocation of the same test binary, with `TMPDIR=/tmp`, reached the assertion at `tests/spool.rs:351` and reproduced the Linux result.

Keep this first slice local. Two prompted reviews of one change, without a comparison group, cannot establish a reduction in review time or missed defects. Broader review automation needs evidence from more changes, including changes for which reviewers have no prior knowledge of the outcome.
