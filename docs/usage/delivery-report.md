# Trace a change from submission to release

Run the report from a LangSpan source checkout. Give it the local Git
repository, the coordinator state, the follower directory printed by
`langspan land`, and a JSON description of the cohort. It reads the event
database and uses authenticated `gh api` GET requests. The local repository
needs the measured commits, merged PR commits and release tags.

```sh
python3 -I -B scripts/delivery_report/report.py cohort.json --repo /path/to/project \
  --state-dir /path/to/langspan-state --follower-dir /path/to/follower
```

Add `--json` for timestamps in Unix milliseconds and durations in
milliseconds. Markdown uses UTC and hours:minutes:seconds. Add
`--logs DIR` to match retained `gate-*.log` copies by candidate SHA.

## Select the cohort

Replace the example values with your repository, workspace, time window,
branch names, exact revisions, verification workflow and historical merge
requirements. Include every promotion attempt, including closed and open
PRs. Record the observed execution mode or use `unknown`.

```json
{
  "repository": "example/project",
  "workspace": "team",
  "trunk": "integration",
  "main": "main",
  "since": "2026-12-03T00:00:00Z",
  "cutoff": "2026-12-05T00:00:00Z",
  "base": "BASE_OID",
  "head": "COHORT_TIP_OID",
  "workflow": ".github/workflows/verify.yml",
  "verifier": "Linux",
  "promotions": [
    {"pr": 17, "mode": "manual", "required": ["Linux", "Content"], "release": "v1.2.0"},
    {"pr": 18, "mode": "follower", "required": ["Linux", "Content"]}
  ]
}
```

The roster spans `base..head` along the integration branch's first parents.
It skips merges and the side histories they import. Pin the head observed
at cutoff. Each source OID counts once, including recorded rebases of the
same source. Identical trees and timestamps can belong to distinct submissions.
Use `submissions` to include accepted OIDs still outside that range, or
to supply recorded readiness. Its keys are full source OIDs and its values
are ISO timestamps with offsets or `null`.

For a promotion containing a merge-back, set `snapshot` to its integration
commit. For an earlier observation of a PR whose head changed, set `head`
to the SHA observed then. The report checks snapshot ancestry and credits a
merge only with head ancestry or an identical squash tree. It verifies that
the release tag contains the merge and uses the release publication time.
For requirements satisfied by an exact-head push, `use_push` maps the check
name to its observed workflow run ID. `required_reviews` lists the review
IDs that supplied required approvals. Other reviews appear in the timeline.
Use `previous_heads` to include verifier runs on superseded heads of that PR.

## Read the intervals

Queue entry and taking the push turn are separate events. A per-run gate
log records gate entry. A check record supplies measured execution time and
the time its result was recorded. A landing receipt confirms the push. For
a missing receipt, an exact-SHA push workflow can supply the first observed
confirmation for its head. Author time is used only for the historical
author-to-main comparison.

If another journal retained a stage timestamp, `stage_records` maps the
landing attempt ID in the report to `queued`, `gate_start` or batch `ready`
timestamps and a `source` naming the record. Use batch readiness only when
the observation establishes readiness for every member. `follower_logs`
lists extra log files relative to `--logs`. Undated text supplies context.
The report reads dated decisions from `state.json` and `runs/*.json`.

Confirmed push to workflow creation (push to dispatch) runs from the
landing receipt to the verifier workflow's `created_at` on the same
snapshot. A missing receipt or creation time leaves the interval unknown.
A PR verifier can include time spent waiting for the PR to open.

Workflow creation to verdict ends when the named verifier finishes,
including when it fails. Both intervals use the original workflow creation
time for reruns. The change median uses the first exact-snapshot verifier.
The attempt median counts each run and attempt once. An attempt needs a
unique matching receipt to measure push to dispatch. Each job shows its
own queue and execution intervals.
Promotion runs from the last observed requirement on the PR to merge.
The exclusive tail measures how much later the final requirement finished
than the penultimate one. A tie contributes zero. The green-to-merge row
starts when the last check passed, including when review finished later.

The report keeps outstanding changes, failed attempts and missing evidence
in their respective counts. An unknown endpoint produces a null interval.
The median uses observed intervals and shows the number omitted. A retained
gate duration alone supplies no absolute start time. A closed PR stops
accumulating observed wait at closure.
