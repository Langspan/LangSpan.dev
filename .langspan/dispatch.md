Resolve issue #{issue} in {repo} (`gh issue view {issue} -R {repo} --comments`). The outcome: the issue's goal is met and proven by real tests (no mocks), and its commits are landed. You decide the steps. Check what the integration branch already has first, since part of it may be done.

Share the checkout and build cache. Create a separate worktree or build folder only for isolation. Remove yours once its work has landed and the tree is clean. Keep concurrent heavy builds to about one per three cores at most. Stop adding agents when load exceeds the core count or the coordinator slows.

An earlier session may have left uncommitted work for this issue in this checkout (`langspan status --all`, `git diff`). If so, continue from it: take that session's lines with `langspan commit --mine --adopt SESSION`, and never take lines that belong to other work.

If the issue's acceptance or evidence asks for a real-host run, do it on the agents' own sign-in, never the owner's, and never auto-approve a prompt by any mechanism. Record it under `docs/evidence/` as other issues did, and run live tests through `tests/live` with both the real-host and the unit tests passing.

Before committing, run `cargo run --release --locked --manifest-path tools/gate-checks/Cargo.toml -- ratchets --check .` on the uncommitted checkout. Fix failures in your changes and report any in another worker's files to the lead.

Before you commit, read your diff. Write the simplest code that does the job. Add an abstraction only for a second caller. Avoid needless allocation or copying on hot paths. Keep data and control flow readable top to bottom. Prefer deleting code to adding it.

Capture each verified lesson in a check, test, type, issue or existing guide. Cite dated evidence or say why nothing merits keeping.

Commit only your own lines with `langspan commit --mine`. Send the full SHAs and your session ID for required review as soon as the change is ready. At acceptance, the reviewer submits the change with `langspan review handoff --rev SHA --summary TEXT --submit --session PRODUCER`. Report the landing receipt. The last commit's message ends with "Fixes #{issue}" when it finishes the issue, or "Part of #{issue}" for a partial step; then say in your final message what remains. If the issue turns out to be done already, comment on it with the evidence (the commit or pull request that did it), close it with `gh issue close`, and stop.
<!-- retry -->

This is session {attempt} on this issue; the earlier ones ended without closing it. Diagnose first: read the end of the last session's output ({log}), the issue's comments and the commits on the integration branch that name #{issue}, and write one paragraph on why they did not close it (too big, vague acceptance, a flaky gate, paused landings, already done). Then fix that cause: finish it; or, if it is more than one session of work, file 2 to 4 child issues with precise acceptance (each body starts "Part of #{issue}", with the same labels), do the first now, and comment the plan; or, if it waits on the owner or an outside account, comment the exact blocker, add the label `blocked` (`gh issue edit {issue} -R {repo} --add-label blocked`) and stop. Start your report with the diagnosis.
