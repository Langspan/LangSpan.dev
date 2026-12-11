# A restarted member keeps its tasks

On 5 December 2026, Claude Code 2.1.337 ran `/clear` in a worker pane on macOS 27.2 arm64 with tmux 3.8. The coordinator recorded the new session as the same member. Its first task list showed the task it had claimed before the clear. [Native hook and ledger capture](claude-clear.json)

The tested implementation is `7182eaf1b983a0936aabd5351e6f261582bfba23`. The host used a fresh temporary scratch directory for this run. The test installed project hooks in a fresh Git checkout, started a real coordinator and launched two Claude Code panes. An additional test hook recorded five fields from each native SessionStart. The driver claimed a task through the CLI, typed `/clear` in the worker pane, and checked the resulting event and task owner. The transition goes through the same core decision for host observations and the same validation for event replay. [Live test](../../../tests/live/claude_swarm.rs) · [Core transition](../../../crates/langspan-core/src/swarm/rebind.rs)

| Acceptance | Evidence on the tested commit |
| --- | --- |
| 1. Keep the member and tasks | The native capture matches both session IDs to the same pane and member. The core test also checks the lead role across two replacements and a verified process resume with the original session ID. |
| 2. Refuse the old session | The core refuses its attach, waiting report, claim and admission. The CLI hook test checks that a fresh Write and a redelivery of an earlier admitted Write both return a Claude permission denial. SQLite returns `lease_valid: false` for the earlier grant. |
| 3. Check the location | The core test passes the right member with a different pane and with a session registered in another workspace. Each refusal names the mismatch. It also covers another member's reserved ID, a headless session and a subagent. |
| 4. Transfer once | The SQLite test reopens the store, replays the original receipt, then sends the observation with a fresh ID. The ledger has one claimed task and the log has one rebound. A separate test compares the full core state after serialized replay. |
| 5. Require a surviving pane | Two scratch coordinators loaded the same fixture with a matching pane. The Joined member accepted a replacement and the Requested member refused it. SessionEnd permits a replacement. A subsequent observed pane exit refuses one. A forged session-ended exit fails replay without changing the state. |
| 6. Read earlier records | The v10 command and event vectors still round-trip. The existing attach vector, joined event vector and frozen decision vectors are byte-identical to the branch base. The compiled conformance adapter replayed all 157 entries from the branch base and all 161 entries from the candidate. |
| 7. Keep the decision in the core | A planted hook function compared `SwarmMemberState::Requested` and the recorded pane. The source ratchet added exactly one failure, directing the hook to report facts through `SwarmAttach`. The pure-core architecture test also checks source imports for effect access. |
| 8. Exercise Claude Code | The native capture pairs the observed `startup` and `clear` hook sources with the coordinator event and resulting ledger entry. It includes the SHA-256 of the executable the driver copied and ran. |

[Focused checks and planted diagnostic](checks.txt) · [Decision and replay tests](../../../crates/langspan-core/tests/swarms/rebind.rs) · [Store test](../../../tests/store.rs) · [Write hook test](../../../tests/swarm_hook.rs)

The original branch base `4922dbdd` and the native capture build `7182eaf1` both failed two restricted-process ratchets for the tmux handoff. The native exercise used its own coordinator.

After the rebase onto `039a5917`, the source ratchets and model references passed. The client contract at `eda242fa` passed all six Rust-source checks. The focused nextest run passed all 35 selected tests, including byte-for-byte attach and rebound vectors, unknown-field rejection, the skill size limit, replay, and the TypeScript client against the coordinator.

The launcher sets the member name in every agent pane it opens. Opening additional member panes from the control pane belongs to Q4 of #1151. The Requested case here uses a stored-state fixture.

To repeat the native exercise with the built executable, run `LANGSPAN_LIVE_BINARY=/absolute/path/to/langspan cargo nextest run --test claude_swarm --run-ignored only`. It needs tmux, asciinema 3, jq, Git and a configured interactive Claude Code.
