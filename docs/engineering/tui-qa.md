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

## Layout contracts

| Task | Case in the [grid suite](../../tests/tui_matrix/gate.rs) |
| --- | --- |
| QA-OPEN | `prior_shell_output_only_in_history` checks the welcome card and looks for the prior shell line in native scrollback. |
| QA-FLOW | `prompt_follows_short_transcript` checks that spare rows sit above the agent line and the status line occupies the last row. |
| QA-DIALOG | `onboarding_border_spans_the_gutter` checks the dialog's left and right borders. |
| QA-COLOR | `visible_cells_use_the_brand_palette` checks foreground and background colors decoded from every reference against the [brand palette](../assets/brand/COLORS.txt). |

The current inline workspace shows agents, edits and conflicts in the transcript and agents row. Progress and Map belonged to the earlier board design. There is no separate screen for either on this base.

## Before release

Run these checks by hand in a real terminal before each release. Tick each size after checking light and dark themes. Start with a fresh workspace, then exercise 4 agents (one per host) and 20 agents (five per host). Record the revision, terminal and any failed step. Resize while an edit is held, then exit and type into the restored shell.

The evidence below comes from the accepted 19 December 05:51 run on `c9a22b4c`. Each golden name identifies two files, `<name>-80x24.txt` and `<name>-120x40.txt`. The dark and light PTY cases use the same files. [Golden directory](../../tests/golden/tui)

| Point | 80×24 | 120×40 | Manual check | Evidence from the accepted run |
| --- | --- | --- | --- | --- |
| 1. Bottom layout | [ ] | [ ] | Watch events arrive. They scroll above the prompt. Spare rows separate the events from the controls. The prompt and footer stay at the bottom. | `workspace`, `stream`, `held` |
| 2. Status bar | [ ] | [ ] | On first run, look for “no agents yet”. With agents, read the path, branch, agent total and conflicts prevented on the left and “? for shortcuts” on the right. Check for a single dim line and the “done · ” prefix after completion. | `workspace` showed the empty state. `held` showed “2 agents · 1 conflict prevented”. The 4- and 20-agent PTYs checked the footer and right hint. |
| 3. Agent line | [ ] | [ ] | Read the line directly above the prompt. As space runs out, check that names with basenames or activity give way to names alone, then counts. Compare counts with the scrollable `/status` roster. Count each waiting agent only as waiting. | `held` showed “Codex theme.css” and “Claude Code waiting”. Four agents showed names at 80 columns and activity at 120. Twenty showed “● 20 working · /status for each” at both widths. All 20 roster entries were reachable. |
| 4. Dialogs | [ ] | [ ] | Open the first-goal dialog. Its full-width rounded dim border replaces all three bottom controls. Check the bold title, dim explanation, blank row, numbered choices, accent ❯ and dim key hint below the box. Try arrows, digits, Enter and Esc. | `onboarding`, `chooser` and PTY keyboard navigation |
| 5. Slash menu | [ ] | [ ] | Type `/`. The menu replaces the footer below the prompt. Names occupy ten columns before dim descriptions. Move the selection and check the accented ❯ and bold name. Filter, complete with Tab, type `/xyz` for the dim no-match hint, then close with Esc. | `slash` and `qa_slash` |
| 6. First goal | [ ] | [ ] | Check the placeholder “Say what you want built, or / for commands”. Enter a goal before choosing agents, including after skipping onboarding. Check the goal in the title and every detected host in the explanation. Try all hosts, the chooser and the first host alone. Confirm that the swarm receives subsequent input. | `first-run`, `onboarding` (one host), `chooser`. The four-host PTY offered “Yes, all four” and included Antigravity alongside Claude Code, Codex and Grok Build. Goal handoff remains unverified on this host. |
| 7. Welcome logo | [ ] | [ ] | Check the full-colour half-block logo, about 24 columns wide, beside the vertically centred name, both welcome lines and “/ for commands”. Start a swarm and watch the logo leave. Below 60 columns, with `NO_COLOR`, or with `TERM=dumb`, check for “◆ LangSpan  say what you want built”. | `first-run`, `stream` and `qa_logo` (raster, resize and fallback cases) |
| 8. Brand | [ ] | [ ] | Compare the logo with the source SVG and the UI with `app.palette`. Outside the logo, coral (#D87859) marks ◆, the selected ❯ and name, and the cursor. Check ordinary text against the terminal foreground and dim text against #A1A1AA. | `first-run`, `slash`, `held`, `qa_color` and `qa_logo`. [Brand artwork](../assets/brand/langspan-icon-dark.svg) · [Palette](../assets/brand/COLORS.txt) |

### PTY and suite results for c9a22b4c

| Live PTY fixture | 80×24 light | 80×24 dark | 120×40 light | 120×40 dark |
| --- | --- | --- | --- | --- |
| 4 agents | Passed | Passed | Passed | Passed |
| 20 agents | Passed | Passed | Passed | Passed |

The checked-in `swarm` golden shows two agents. QA-GOLDENS-4-20 tracks the corresponding four- and twenty-agent golden files. The run record is `logs/codex/QA-CHECK-implement-054918.log` in the swarm logs.

| Integration target | Passed | Failed | Ignored |
| --- | ---: | ---: | ---: |
| `redteam_cli_tui` | 35 | 2 | 6 |
| `redteam_dialog` | 1 | 0 | 1 |
| `redteam_status` | 3 | 0 | 1 |
| `redteam_swarm_enter_exits` | 1 | 0 | 1 |
| `redteam_swarm_goal` | 0 | 1 | 1 |
| `live_terminal` | 26 | 0 | 1 |
| `tui_matrix` (includes hero tape oracle) | 33 | 0 | 1 |
| `qa_logo` | 9 | 0 | 1 |
| `qa_color` | 1 | 0 | 1 |
| `qa_slash` | 2 | 0 | 1 |

`cargo test --no-fail-fast` across these ten targets exited 101. The host denied process identification (OS error 1) in `swarm_start_goal_host_pick_enter`, `swarm_start_with_a_tmux_server_running` and `rt_swarm_goal`. The remaining CI TUI filters passed (three `daemon semantic::live::` tests and one `swarm_launch menu::` test). Both `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings` exited 0.
