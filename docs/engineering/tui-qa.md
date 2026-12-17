# Terminal regression gate

Run `cargo nextest run --locked --test tui_matrix` for the inline terminal and hero tape. Run `LANGSPAN_REQUIRE_TOOLS=1 cargo nextest run --locked --test swarm_launch -E 'test(=tui::inline_swarm_prevents_a_conflict_and_explains_it)'` for the two-agent tmux flow. Both suites run in the full Linux merge-queue and macOS post-merge checks.

| Check | What the test observes |
| --- | --- |
| [Onboarding](../../tests/tui_matrix/gate.rs) | `approve_onboarding` approves Grok Build, verifies the installed hook in the scratch home, opens the slash menu, exits and sends input to the restored shell. The command path puts [fake service managers](../../tests/support/exec.rs) first. |
| [Workspace, slash menu, stream, held edit and /why](../../tests/tui_matrix/gate.rs) | `dark_80x24`, `light_80x24`, `dark_120x40` and `light_120x40` drive the binary in a PTY. The file holder, refusal and reply appear before the grid is captured. The larger terminal shrinks while the edit is held. Both sizes must show the resumed edit and preserve the entire wrapped path at column three. |
| [Swarm](../../tests/swarm_launch/tui.rs) | Two stand-ins join after `/swarm add dark mode`. The lead starts with the goal as its prompt. The four grid cases also open a seeded roster in `langspan live`. |
| [Exit](../../tests/tui_matrix/gate.rs) | `second_interrupt_restores_the_shell_and_preserves_history` captures the first interrupt's prompt and checks shell input and scrollback after the second. |
| [Layout and style](../../tests/support/tui_grid.rs) | At each capture the prompt has three bordered rows, the status immediately follows it, and the parser reports no overflowing row or alternate screen. Stream markers and details have distinct gutters. The grid excludes ✻, ✶ and ✳. |
| [Hero tape](../../tests/tui_matrix.rs) | `the_committed_recording_drives_the_real_binary_through_the_story` checks the commands and screen waits in story order. Companion tests execute the recording's gate and stand-ins. |

The [goldens](../../tests/golden/tui) store the visible rows with SGR styles and cursor moves. Light and dark runs each compare every byte against the same reference while the terminal supplies its default foreground and background. The [fixture clock](../../tests/tui_matrix/clock.rs) starts at noon UTC on 16 December 2026. Test actions advance it. The [PTY driver](../../tests/support/tui_grid.rs) answers cursor queries and waits for a completed draw. To inspect a changed render, set `LANGSPAN_TUI_CAPTURE_DIR` to an existing scratch directory. Review the captured file alongside the committed reference before updating it.

## Pending contracts

| Task | Case to enable in the [grid suite](../../tests/tui_matrix/gate.rs) |
| --- | --- |
| QA-OPEN | `prior_shell_output_only_in_history` checks the welcome card and looks for the prior shell line in native scrollback. |
| QA-FLOW | `prompt_follows_short_transcript` checks that a short transcript leaves the spare rows below the status line. |
| QA-DIALOG | `onboarding_border_spans_the_gutter` checks the dialog's left and right borders. |
| QA-COLOR | `visible_cells_use_the_brand_palette` checks foreground and background colors decoded from every reference against the [brand palette](../assets/brand/COLORS.txt). |

The current inline workspace shows agents, edits and conflicts in the transcript and agents row. Progress and Map belonged to the earlier board design. There is no separate screen for either on this base.

## Before release

- [ ] At 80×24 and 120×40, type, resize and exit in a real terminal. Check how the interaction feels.
- [ ] Compare the mark and accent in light and dark terminals with the [brand artwork](../assets/brand/).
