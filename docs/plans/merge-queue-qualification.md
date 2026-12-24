# Qualify the main merge queue

The lead runs this drill in a disposable organization repository eligible for
GitHub merge queues. Use its default branch `main` and integration branch
`trunk`. Keep the production promotion hold throughout the drill. Retain the
commands, UTC timestamps, run URLs, check and job inventories, queue entry
IDs, both parent OIDs, tree OIDs and merged PRs, including failed attempts.

1. Seed both scratch branches with the reviewed workflow and policy commit.
   For `Langspan/langspan-queue-drill-r2`, use the
   [checked workflow reseed and reviewed rollout](https://github.com/Langspan/LangSpan.dev/blob/cc76ecdaf865a8d863ac21afc47f0c5c108ee401/docs/evidence/queue-drill-round2/scratch-variation/README.md)
   on every seed. Verify both staged trees before installing the trusted policy.
   For other scratch repositories, enable Actions at setup. Enable Issues,
   create the `trunk-red` label and configure
   `LANGSPAN_QUEUE_BRANCH=main` **in scratch**. Enable merge commits and
   apply the proposed JSON to scratch. The watcher uses the default branch’s
   code and job token with Actions/Issues read and Contents/Pull requests
   write. The follower’s `gh` sign-in needs repository write and Actions
   variables read. Test each identity without a ruleset bypass.
2. Add a scratch-only required commit status named `Qualification latch`.
   Publish success on the promotion PR head and its test merge commit if GitHub
   uses that SHA for PR checks. Leave the status pending on each new group.
   This gives the lead control over the last outstanding requirement. With
   `r=OWNER/SCRATCH`, release a particular candidate with
   `gh api "repos/$r/statuses/$group" -f state=success -f context='Qualification latch'`.
3. On the authorized macOS verifier start `langspan promote --follow` for
   a small scratch trunk change. Observe the same-repository snapshot PR.
   Check the effective rules with `gh api "repos/$r/rules/branches/main"`.
   Save the `merge_group` payload and the first-attempt job inventory. Verify
   the group’s checkout, base, head and tree, all six Linux shards, test
   counts, frozen decisions, TypeScript, Workflows, Content and Trunk hold.
   Compare the base policy paths against both candidate and current trunk.
   A change to the verifier needs a separately reviewed policy rollout.
   Repeat with a documentation-only change. Check supported permissions and
   that the GraphQL entry’s base/head commits identify this group.
4. After Trunk hold **passes** and while the latch is pending, plant a
   failing trunk postsubmit on a later push. Let the real reporter open
   `trunk-red`. Capture the earliest failed job time, issue creation,
   watcher start, removal request, reply and membership readback. Release
   the latch on the old group. Require the old entry absent, the PR open
   and main unchanged. Repeat with a human-labeled issue and multiple
   queued PRs. A failed read or a locked entry requires a recorded outcome.
5. Exercise the opposite order in scratch. Gate the watcher's job on a
   scratch-only environment approval for this run and its scheduled sweeps.
   After a fresh group passes Trunk hold, open red, release the latch, wait
   for the scratch main update, then release the watcher. Require a failed
   watcher run containing `already_merged`, the actual PR number, merge
   time and commit. Re-run the watcher while red. The historical scan must
   recover that merge even with an empty queue. Remove the scratch delay.
6. Separately, withhold an expected shard or deny the hold job Actions
   read in a disposable copy of the base policy. Require a failed Trunk
   hold on the exact group and no main update after releasing the latch.
   Move the PR head and then the base in separate runs. The old group must
   lose eligibility. Restore the reviewed policy and original permissions.
7. For a held, unmerged promotion, land the authorized repair, retain its
   successful full push evidence, then close the issue. Leave the follower
   running. Require a fresh queue entry for the same eligible PR and head,
   or a verified replacement carrying the work if the snapshot itself failed.
   Restart the controller after enqueue and count entries. Release the new
   latch and require exactly one main update with the verified tree and
   preserved ancestry. No one manually enqueues the repaired promotion.
8. Report each source-red-to-confirmation and watcher-start-to-confirmation
   interval, including missed events, scheduling delays, timeouts and merges
   that beat dequeue. Archive watcher job logs. An unreadable history, an
   unaccounted main update, a skipped required workload or manual recovery
   fails qualification. Record any other queue producer's recovery separately.
   The release app owns its PR under #1271.

## Production cutover

### Follower recovery decision, 5 December 2026

The per-user coordinator already inspects private follower journals after a
session exits. Give that monitor responsibility for unfinished delivery. Run
the existing promotion assessment under the checkout's follower lock. The
service manager already restarts the coordinator. A second host service would
need its own installation, identity, wakeups and cleanup for every checkout.

Freeze the recovery trial before rollout. End the controlling terminal after
the server accepts an enqueue and before its reply reaches the follower.
Require a supervisor decision on the same PR and tree, one enqueue request,
the original wall deadline and one additional probe charged to the original
retry budget. Adopting an existing entry consumes no hosted-run reservation.
Repeat with an exhausted budget and with a changed destination. Neither may
advance the repository. Keep legacy journals readable. Record actor, process,
candidate, destination and effective policy independently for each trial.

Give the owner the traces and ask whether per-entry acknowledgement and
reconciliation satisfy the hold contract. Keep main held if the owner needs
a guarantee from the instant trunk turns red. After approval, deploy the
qualified workflows and trusted base policy under existing protection.
Re-read ruleset 28212337, including its bypass actors, and reconcile any
drift with the lead. Apply the reviewed proposal, reconcile
`.github/desired-settings.json`, then set the production branch variable.
The variable is the last client enablement step. Observe the first actual
group and main update. If stopping the rollout, retain the watcher and
reconcile every in-flight entry before disabling the queue or its variable.
