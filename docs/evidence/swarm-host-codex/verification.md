# Codex workspace verification, 5 December 2026

The resolver run passed 29 focused tests, including the existing Claude
and linked-worktree controls. With CLI and TUI registration, the focused
run passed 55 tests. The installed-hook replay passed all six tests.
The Rust wire contracts passed three tests and the TypeScript source
contracts passed six. The Rust contracts also count toward the focused run.

At `4a79428c`, the full workspace run through `heavy.sh` passed all
3,798 selected tests across 274 binaries in 418 seconds. Nextest reported
42 skipped. The four doc-test targets contained zero tests. Tier 1,
workspace Clippy with warnings denied, formatting and ratchets passed.
The native owner-answer criterion remains open. The retained permission
run shows the waiting prompt and the jump to its pane.
[Permission capture](wait.json)

## Failures observed before the change

| Test | Log excerpt | What changed |
| --- | --- | --- |
| `test_codex_project_joins_in_its_registered_workspace_and_receives_the_brief` | `'lsh1-root-4e398a89e6763d426f71baa175ea368f' != 'replay'` | The launcher resolves the installed Codex project through the hook resolver. |
| `conflicting_project_workspaces_refuse_before_start` | Exit 0, `"workspace_id":"team-a"` | The launcher reports both registrations before opening panes. |
| `test_inherited_codex_hook_joins_the_linked_worktrees_own_workspace` | `'lsh1-root-06ebbe849e14245f271538290cf46e97' != 'linked-team'` | The inherited hook resolves the current worktree's registered ID. |
| `test_user_hook_adopts_the_launchers_project_workspace` | `Codex hooks do not cover .../other.` | Preflight reads the user hook's root without registering a competing workspace. The saved earlier preflight build reproduced this with the corrected fixture. |
| `test_preflight_refuses_changed_untrusted_and_disabled_hooks` | `A swarm is running in this workspace.` for all three cases | Codex hook trust and coverage now run before the swarm starts. |
| `start_picker_assigns_codex_to_a_member_and_the_lead` | Missing `Member 1: Codex` | The picker retains the selected host for each role and passes it to the CLI. |

## Other failures during qualification

- `a_start_is_refused_before_anything_opens` reported “A reserved session ID must start with its host name and a dot.” That binary also omitted the new conflict test. A worktree-specific compiler wrapper in the shared build directory produced the expected inventory. A separate copy taken after releasing the build lock failed replay setup with “codex is not offered for swarms yet” and ran zero tests. The final executable was copied while holding the build lock.
- `every_form_of_the_always_loaded_skill_is_at_most_3500_bytes` reported “claude-code: 3595 bytes.” The skill text was shortened against the existing limit.
- `workspace::codex_project_member_joins_and_receives_its_brief` failed inside `test_user_hook_adopts_the_launchers_project_workspace` with “Codex hooks do not cover .../other.” The installer used the fixture home's default coordinator. Passing the launcher's state directory to the fixture installer preserved the original join assertion.
- `cargo fmt --all --check` reported `Diff in .../tests/swarm_launch.rs:16`. Reordering the test module declarations matched rustfmt. Formatting and workspace Clippy then passed.
- The first preflight implementation triggered three ratchets: “151 index expressions, baseline 138”, “module swarm now depends on hook”, and “process count 1 exceeds baseline 0”. The adapter now decodes typed hook records and uses the bounded process API. The next check flagged “module swarm now depends on codex”. Its declared edge lets the launcher ask the Codex adapter about active hooks. The adapter uses the existing workspace resolver. The final ratchet check passed.
