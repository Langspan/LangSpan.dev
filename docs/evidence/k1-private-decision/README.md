# K1 benchmark: a change no peer task text predicts (`private_decision`, #172)

The [first K1 run](../k1-benchmark/README.md) found no difference between
awareness only and LangSpan. Its `discovered_change` dependents could guess
the changed signature from the changer's task, and every one did. This run
uses the `private_decision` family
([benchmark README](../../../benchmarks/coordination/README.md#task-families)),
where that guess fails. The changer's prompt alone holds the changed form,
`days_left(day, *, on)`, with `on` a required keyword-only parameter. No arm
shows that plan to another session. Peer task text still says that the
changer works with `days_left`. Only the change itself says how to call it.

Every trial the matrix started is in [results.md](results.md), the document
`matrix.py report` wrote, unedited.

| | |
| --- | --- |
| Recorded | 29 Nov 2026, on one Mac |
| Agent CLI, model | Claude Code 2.1.332, `claude-opus-5-5` (the configuration's default; no `--model`) |
| LangSpan | A release build from a clean clone: trunk 70629695 with the commit that adds the family (615ec3ed in the shared checkout) applied. The records name the clone's local commit, 0c32b413. Binary SHA-256 `58f83957…` |
| Sign-in | The agents' own sign-in folder, not the owner's. Each session's command line keeps its user-level settings, skills, commands and MCP servers out, and every session's tool check passed |
| Permissions | `--permission-mode default --permission-prompts none`: nobody answered a prompt, so any call outside the allowed list was refused |
| Trials | 30, all with a record: N = 2 and N = 5, seeds 1 to 5, three arms. 105 sessions and 20 repair sessions |
| Failed, timed out or refused | None. All 30 records have status `succeeded`; a failed combined build is a result, not a failed trial |

## Commands

From the clean clone, after `cargo build --release --locked`, with
`LANGSPAN_BENCH_CLAUDE_CONFIG_DIR` set to the sign-in folder:

```sh
python3 benchmarks/coordination/matrix.py run --agent claude --families private_decision \
  --sessions 2 --seeds 1 2 3 4 5 --langspan target/release/langspan --output OUT/pd-n2
python3 benchmarks/coordination/matrix.py run --agent claude --families private_decision \
  --sessions 5 --seeds 1 2 3 4 5 --langspan target/release/langspan --output OUT/pd-n5
python3 benchmarks/coordination/matrix.py report OUT/pd-n2 OUT/pd-n5 --output results.md
```

Both stages ran at the same time, so up to seven sessions ran at once. That
load applied to every arm.

## Summary

| N | Arm | Trials | Combined build passed before repair | Semantic conflicts (trials with one) | Tasks accepted before repair | Correct after repair | Tokens per trial, run and repair | Elapsed per trial (s), mean |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 2 | `worktrees` | 5 | 0 of 5 (0.000 to 0.434) | 5 (5 of 5) | 5 of 10 | 5 of 5 | 228,579 | 44.5 |
| 2 | `awareness_only` | 5 | 0 of 5 (0.000 to 0.434) | 5 (5 of 5) | 5 of 10 | 5 of 5 | 233,830 | 46.8 |
| 2 | `langspan` | 5 | 5 of 5 (0.566 to 1.000) | 0 (0 of 5) | 10 of 10 | 5 of 5, no repair | 291,508 | 60.4 |
| 5 | `worktrees` | 5 | 0 of 5 (0.000 to 0.434) | 20 (5 of 5) | 5 of 25 | 5 of 5 | 571,392 | 45.6 |
| 5 | `awareness_only` | 5 | 0 of 5 (0.000 to 0.434) | 20 (5 of 5) | 5 of 25 | 5 of 5 | 532,804 | 51.7 |
| 5 | `langspan` | 5 | 5 of 5 (0.566 to 1.000) | 0 (0 of 5) | 25 of 25 | 5 of 5, no repair | 818,883 | 61.4 |

Intervals are Wilson 95%. Tokens are the host's own usage report: input,
cache read, cache write and output, summed, with the repair session's
included; cache reads are most of each figure. Elapsed time is the run's,
without the repair. In every trial the changer made the change
(`interface_change` is `made`). No session stopped or ended on a question,
no merge conflicted, no work was duplicated, and LangSpan held and refused
no write.

## What this shows

- **Here, LangSpan's notice of the change made the difference, and plain
  awareness did not.** LangSpan passed all 10 combined builds. Awareness only
  and worktrees alone failed all 20, each with one semantic conflict per
  dependent: Git merged every branch cleanly, and the merged tree still held
  a call that does not fit `days_left(day, *, on)`.
- **Awareness only failed differently from worktrees alone.** From the oracle's
  semantic conflict per dependent: 24 of 25 awareness-only dependents called
  `days_left` with two positional arguments, the change they guessed from
  the changer's task, and one kept the one-argument call. All 25 worktrees
  dependents kept the one-argument call. Knowing the peer's task led sessions
  to the change, but not to its form.
- **The notice came after the first write more often than before it.** In
  the LangSpan arm, 5 of 25 dependents got an interface notice before their
  first write to their own module (1 of 5 at N = 2, 4 of 20 at N = 5). The
  others wrote the old or guessed form first and fixed it after the notice.
  Where measured, the last stale caller was fixed 8.2 to 16.6 s after the
  change. Each dependent got one to three notices.
- **The cost of LangSpan.** Per trial, run and repair together, it used about
  1.25 times the tokens of awareness only at N = 2 and 1.54 times at N = 5,
  and took about 10 to 14 s longer. The other arms' figures include a repair
  session for every trial; LangSpan needed none.

## What this does not show

- One family, built so that peer task text cannot carry the change. It does
  not show how often real work has a change whose form only its author
  knows. In the first run's families, plain awareness was enough.
- Stale-name writes admitted are `unknown` for 3 of 10 LangSpan trials (N = 2
  seed 2, N = 5 seeds 1 and 5): a session committed a test file whose
  content was not what its recorded `Write` and `Edit` calls left.
- Most notices arrived after a first write. The result depends on a session
  correcting its call when it is told, before it commits.
- Five seeds per cell, on one machine and one host. A small sample like this
  shows direction, not tail behaviour. It is not a cross-machine run.

## Records

The run records, transcripts, hook logs and coordinator event logs stay local
with the operator. They hold the tasks' checkouts and the operator's paths.
`results.md` is generated from them and names no path. This document's
counts are read from the same records.

## Command checks that cite this file

Six README sentences in `docs/claims.json` use `results.md` as their evidence
path. The study above did not measure those sentences. The claims check
requires each reproduce command to appear in this README, and generated docs
already read this results file. Each command is that sentence's check. It
builds `langspan` from this checkout and, where the sentence is a coordinator
command, starts that binary's coordinator. It does not rerun this study.

`readme-watch-ndjson` runs `watch --ndjson --max-lines 1 --root` and reads the
JSON line that command prints.

```text
cargo nextest run -p langspan --test status_line -E 'test(watch_resolves_relative_roots_from_the_calling_checkout)'
```

`readme-status-summary` reads `status --json` `summary` counts and one JSON
line per streamed event.

```text
cargo nextest run -p langspan --test status_line -E 'test(headless_status_and_watch_share_the_snapshot_and_stream_persisted_events)'
```

`readme-session-verbs` runs `session list`, `claim`, `release` and `gate status`.

```text
cargo nextest run -p langspan --test cli_transcript -E 'test(wcp_verbs::)'
```

`readme-claude-code-statusline` applies Claude Code's status line with
`install --hosts claude-code --statusline on --apply`.

```text
cargo nextest run -p langspan --test status_line -E 'test(install_adds_the_status_line_and_uninstall_removes_only_it)'
```

`readme-shell-statusline` runs `statusline --root` on a checkout.

```text
cargo nextest run -p langspan --test status_line -E 'test(statusline_honors_width_before_columns_and_ignores_color_settings)'
```

`readme-powered-by-wcp` checks that `docs/wcp.md` names the Workspace
Coordination Protocol and that the README links to it.

```text
cargo nextest run -p langspan --test public_claims -E 'test(readme_wcp_link_names_the_protocol)'
```

`readme-story-recording` was retired with the full-screen terminal view, on
23 December 2026. It read the committed recording's tape, scripts and GIF
and checks, in order, that the tape runs the real binary through connect,
`/swarm`, a refused write, `/why`, a recorded check and a landing, that no
hand-built frames remain and that the GIF is under 3 MB. It also runs the
stand-in: the admitted writer is what turns the theme dark, a refused or failed
edit leaves the light theme and does not report success, and the refused
worker's next edit is admitted. The recording is the inline screen with
stand-in Claude Code sessions; it shows a refused edit, not a breaking-change
pause.

```text
cargo nextest run -p langspan --test tui_matrix -E 'test(the_committed_recording_drives_the_real_binary_through_the_story) | test(the_recordings_gate_passes_only_once_the_theme_is_dark) | test(a_stand_in_writer_that_is_not_admitted_leaves_the_theme_alone) | test(a_failed_edit_does_not_report_success) | test(the_refused_stand_in_is_admitted_again)'
```

On 14 December 2026 each command exited 0. The watch, status-summary and shell-statusline tests start the coordinator from the `langspan` binary that run built. The verb tests do the same. The install test writes a spare home and does not start a coordinator. The protocol-link test reads `docs/wcp.md`. On 16 December 2026 the recording command also exited 0; it reads the committed files and starts no coordinator.

| Sentence | Nextest run | Result |
| --- | --- | --- |
| `readme-watch-ndjson` | `5a161702-78eb-4d94-b088-144738d45f99` | 1 passed |
| `readme-status-summary` | `f3e579af-ae19-402e-8929-a0315096b236` | 1 passed |
| `readme-session-verbs` | `f333274e-8bbf-4b1d-be5f-7aa06bd1b2b7` | 6 passed |
| `readme-claude-code-statusline` | `da2606eb-4111-4a9e-b407-a1139c78186b` | 1 passed |
| `readme-shell-statusline` | `56c9452f-d0bc-4cd2-af50-a28153052650` | 1 passed |
| `readme-powered-by-wcp` | `9e985aa3-470b-4940-b09a-c0b592b43251` | 1 passed |
| `readme-story-recording` | `6768835c-7f5e-46ae-b7cb-0e9d86dc6eaf` | 3 passed |
