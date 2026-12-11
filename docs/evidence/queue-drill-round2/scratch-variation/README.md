# Reseed the round-two scratch workflow

On 6 December 2026 the owner chose disk cleanup on GitHub-hosted runners in
`Langspan/langspan-queue-drill-r2`. The Linux build lost its cleanup during
the 5 December reseed. A later hosted attempt reported ENOSPC. Scratch
commits `f6d4a961` and `22ddb31e` put cleanup first in the build and shard
jobs. The [patch](check-yml.patch) restores those steps, guards each on
`runner.environment` and measures the root filesystem before and after.
[Hosted failure](../hosted-linux-qualification.json) · [Earlier preflight](../receipt.json) · [Operator reseed window](../reseed-window.json)

## Prepare every seed

The workflow verifier that `self-check.sh` and `reseed.sh` call was removed;
see git history at 08735333. Restore it from there before running them.

From the LangSpan.dev checkout, set `source` to the reviewed upstream commit.
Run these commands in Bash. Keep the output in the review directory. Install
that file as `.github/workflows/check.yml` in the scratch seed before making
the policy and candidate commits. Preserve the candidate's work and include
the new trusted main in its ancestry.

```bash
set -euo pipefail
v=docs/evidence/queue-drill-round2/scratch-variation
source=8b518a8aaded9c94f057ce1bbf477babb6b28fe6
w=.github/workflows/check.yml
audit=$(mktemp -d)
git show "$source:$w" > "$audit/upstream"
sh "$v/self-check.sh" "$source"
sh "$v/reseed.sh" "$source" "$audit/check.yml"
```

The reseed copies upstream, applies the patch, and compares every byte
against the upstream workflow plus the two approved insertions. A context
failure or any other delta stops it before it writes the output.

## Review the two local commits

For this rollout, use the commits below in the qualification checkout.
On a future reseed, freeze its reviewed commits and branch parents here.
Repeat the comparison on **each staged workflow**. For this pair the only
other difference between the trees is the existing scratch submission.

```bash
policy=06d6beeca97f444571db68fe90ef1f6c8fb7617e
candidate=244e5104b5708bc7b76855bd41d2ce92be62ecd5
old_main=cb13fd2bcb401415de8c0b371a6e5e6678df93d9
old_trunk=421e1effb0f8f6dd659a41bfb21c7b9361f73436
test "$(git rev-parse "$policy^")" = "$old_main"
test "$(git rev-parse "$candidate^1")" = "$old_trunk"
test "$(git rev-parse "$candidate^2")" = "$policy"
for tip in "$policy" "$candidate"; do
    git show "$tip:$w" > "$audit/$tip.yml"
    python3 -I -B "$v/verify.py" "$audit/upstream" "$audit/$tip.yml"
    cmp "$audit/check.yml" "$audit/$tip.yml"
    test "$(git diff --name-only "$tip^1" "$tip")" = "$w"
done
test "$(git diff --name-only "$policy" "$candidate")" = docs/qualification-scratch.md
git diff "$source" "$candidate" -- "$w"
```

## Lead commands after review

Use the same Bash session. The historical operator script
(`dlv-window-01a24735.py`) installed the staged refs in the ruleset window
recorded above. For this repair, install trusted main during the pause.
Restore protection before the one paid trunk push. Keep the follower stopped
through setup. Save command output and UTC times with the rollout receipt.

```bash
r=Langspan/langspan-queue-drill-r2
url="https://github.com/$r.git"
api="repos/$r"
rule="$api/rulesets/28802817"
head_of() { gh api "$api/git/ref/heads/$1" --jq '.object.sha'; }
paused() { gh api "$api/actions/permissions" | jq -e '.enabled == false'; }
paused
if launchctl print gui/"$(id -u)"/dev.langspan.qualification.d43ef86f > "$audit/service" 2>&1; then exit 1; fi
grep -F 'Could not find service' "$audit/service"
test "$(head_of main)" = "$old_main"
test "$(head_of trunk)" = "$old_trunk"
operator=${QUALIFICATION_OPERATOR:?set the owner-approved scratch login}
test "$(gh api user --jq .login)" = "$operator"
gh api --paginate --slurp "$api/collaborators?permission=admin&per_page=100" |
    jq -e --arg operator "$operator" 'add | map(.login) == [$operator]'
gh api --paginate --slurp "$api/rulesets?includes_parents=true&per_page=100" |
    jq -e 'add | map(.id) == [28802817]'
gh api "$rule" | jq -S 'del(.updated_at)' > "$audit/before"
jq -S '.rulesets[0] | del(.updated_at)' "$v/../protection-after.json" > "$audit/reviewed"
cmp "$audit/before" "$audit/reviewed"
git push --atomic "$url" "$policy:refs/heads/qualification/cleanup-main" "$candidate:refs/heads/qualification/cleanup-trunk"
test "$(head_of qualification/cleanup-main)" = "$policy"
test "$(head_of qualification/cleanup-trunk)" = "$candidate"
paused
(
    restore() {
        echo '{"bypass_actors":[]}' | gh api -X PUT "$rule" --input - > "$audit/restored"
    }
    trap restore EXIT
    trap 'exit 1' HUP INT TERM
    echo '{"bypass_actors":[{"actor_type":"RepositoryRole","actor_id":5,"bypass_mode":"always"}]}' |
        gh api -X PUT "$rule" --input - > "$audit/window"
    jq -e '.current_user_can_bypass == "always" and .bypass_actors == [{"actor_type":"RepositoryRole","actor_id":5,"bypass_mode":"always"}]' "$audit/window"
    for f in before window; do
        jq -S 'del(.updated_at,.current_user_can_bypass,.bypass_actors)' "$audit/$f" > "$audit/$f.rules"
    done
    cmp "$audit/before.rules" "$audit/window.rules"
    git push "$url" "$policy:refs/heads/main"
    test "$(head_of main)" = "$policy"
)
gh api "$rule" | jq -S 'del(.updated_at)' > "$audit/after"
cmp "$audit/before" "$audit/after"
paused
```

**Spend gate.** Stop here until the lead reconciles the saved allowance and
authorizes the paid push. The ledger has used 38 of 50. Push 2, open 3 and
enqueue 7 consume all 12 remaining. The queue performs the merge. Edit and
close cost zero. The saved allowance of 11 is one short. Preserve the
journal, reservations and deadline.

```bash
test "$(head_of main)" = "$policy"
test "$(head_of trunk)" = "$old_trunk"
test "$(head_of qualification/cleanup-trunk)" = "$candidate"
gh api "$rule" | jq -S 'del(.updated_at)' > "$audit/before-spend"
cmp "$audit/reviewed" "$audit/before-spend"
gh api -X PUT "$api/actions/permissions" -F enabled=true
gh api "$api/actions/permissions" | jq -e '.enabled == true'
git push "$url" "$candidate:refs/heads/trunk"
test "$(head_of trunk)" = "$candidate"
```

After the first-attempt trunk postsubmit finishes, check the full job
inventory with the trusted admission function. Retain the build and shard
resource logs. Close #5 only on the exact passing head. A failed or missing
proof leaves the hold open.

```bash
git show "$policy:scripts/trunk-hold.py" > "$audit/trunk-hold.py"
git show "$policy:.langspan/promotion.json" > "$audit/policy.json"
GH_REPO="$r" python3 -I -B - "$audit" "$candidate" <<'PY'
import json, runpy, sys
from pathlib import Path
audit = Path(sys.argv[1])
hold = runpy.run_path(str(audit / "trunk-hold.py"))
hold["push_proof"](sys.argv[2], json.loads((audit / "policy.json").read_text()))
PY
run=$(gh run list -R "$r" --workflow check.yml --event push --commit "$candidate" --json databaseId --jq '.[0].databaseId')
gh run view -R "$r" "$run" --attempt 1 --log > "$audit/trunk-push.log"
test "$(head_of trunk)" = "$candidate"
test "$(head_of main)" = "$policy"
gh issue close 5 -R "$r" --comment "Verified the full first-attempt trunk postsubmit on $candidate in https://github.com/$r/actions/runs/$run."
```

## Local preparation evidence

Both commits contain workflow blob `d8dae31b74c70d026faad19ca2fc3353408b8e02`.
The diff from the upstream revision above adds 14 lines in two hunks.
All 24 admission policy paths match across the two trees. Actionlint passed
in the candidate checkout with its repository configuration. The plain-copy
control failed before implementation. The five local reseed checks passed.

## Scratch rollout on 6 December 2026

The owner corrected the campaign ledger to 38 of 50 used and 12 remaining.
This was an operator intervention. GitHub listed 34 completed first attempts
in this repository. The old follower had counted 47600819343, 47603163598
and 47607213483. It had no pending push receipt, PR, enqueue intent or
queue entry. Both scratch PRs were closed and the main queue was empty.

The original deadline expired at 06:55:38.451 UTC. With Actions disabled,
the original qualification binary ran `langspan promote --follow` on the
saved checkout and state directory. Entry 44 recorded terminal failure.
The deadline, initial allowance of 14, remaining allowance of 11, and all
three attempts survived recovery. All 43 prior journal files matched their
pre-recovery SHA-256 checksums.

The operator ran `self-check.sh`, `reseed.sh`, and `verify.py` on both
reviewed tips, then staged both refs with `git push --atomic`. With Actions
paused, the operator installed `06d6beec` on scratch main and restored
ruleset 28802817. Its readback matched the reviewed ruleset after excluding
the update timestamp. The staged candidate matched the workflow on main.
After enabling Actions, the operator pushed `244e5104` to scratch trunk
at 11:52 UTC. The paid repair push reserves two runs.

| Run, attempt 1 | Result | Campaign used |
| --- | --- | ---: |
| [47646128803](https://github.com/Langspan/langspan-queue-drill-r2/actions/runs/47646128803), trunk push | Passed on `244e5104` | 39/50 |
| [47648086364](https://github.com/Langspan/langspan-queue-drill-r2/actions/runs/47648086364), scheduled Rust checks on main | The lead cancelled this additional run | 40/50 |
| [47648344083](https://github.com/Langspan/langspan-queue-drill-r2/actions/runs/47648344083), push completion watcher | Passed | 41/50 |

The build and all six shards logged 13G available before cleanup and 30G
afterward. The build uploaded a 3,356,114,654-byte archive. The six shard
summaries recorded 3,792 tests run and passed. Trusted main's `push_proof`
verified all 12 required jobs on the first attempt. The operator closed
scratch issue #5 at 12:17:39 UTC after checking both live branch heads.

The 10-run forecast above assumes the promotion snapshot already exists.
The scratch configuration enables snapshots and the remote lacks
`promote/244e5104b570`. The qualification binary built at `d43ef86f`
reserves two runs for that push in `open_pull`, three for the PR and seven
for enqueue. The route therefore needs 12 after the repair push. The
final inventory left nine even before reserving the snapshot push. The
operator stopped before starting a new follower. No new allowance was
issued. Scratch Actions were disabled with all 37 visible runs complete.

A subsequent operator-started follower that enqueues this candidate and
gets its tree merged would demonstrate one scratch promotion after setup.
Recovery within the old obligation's limits, automatic initiation from a
landing, and qualification across multiple successes would remain unproven.
