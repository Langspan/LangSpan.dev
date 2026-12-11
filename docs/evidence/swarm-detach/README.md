# Return to an existing swarm

On 5 December 2026, commit `1c72eb1e8b0e241c02fc1ad6ea1d82daceb6430f`
ran on macOS arm64 with Rust 1.100.0, tmux 3.8 and
`LANGSPAN_REQUIRE_TOOLS=1`. The fixture used a temporary Git checkout,
a real coordinator and SQLite store, and executable stand-ins for Claude Code
that ran the installed SessionStart hook. The private return went through the
CLI and then through Enter on the bare front door after a daemon restart.
[Terminal output](terminal.txt) · [Focused test output](focused.txt)

| Acceptance | Observation |
| --- | --- |
| 1. Detach and return | Both visits reached `langspan-s7218c9e0`. Exactly two agent processes started. PID 13713 wrote a heartbeat while detached. All three pane IDs and PIDs survived, and task `t1` retained its owner. |
| 2. Coordinator restart | The private exercise killed and restarted the daemon before the second visit. The SQLite test recovered the recorded location and original receipts, rejected a conflicting request ID and counted each exit and end once. The deterministic clock test checked both sides of the original join deadline. |
| 3. Owner's tmux | Returning selected window `@1`. Five `diff -u` comparisons of session, server and window options, key bindings and the configuration file exited 0 with empty output. |
| 4. Other terminal contexts | From outside tmux and from a second live server, the CLI printed the owner's socket and a shell-quoted attach command for session `$0`. The owner's active window stayed at `@0` during both calls. |
| 5. Confirmed loss | Killing the private server produced one member-exited event and one swarm-ended event with reason `server_gone`. Removing the enclosing session also ended its swarm while an unrelated session on the server remained reachable. Core replay released the affected claim and preserved the other workspace's swarm. |
| 6. Unknown state | An unreadable success response and a timed-out tmux command each produced an error. The tests compared the complete roster and task list to the values before the probe. |
| 7. Older records | The slice 2 start vector still reserved its roster. Attach reported recovery through the original tmux session when location was absent. The v10 event vectors round-tripped byte for byte. |
| 8. Enforcement | In a scratch copy of the tested commit, a `langspan::tmux::Tmux` import in `src/cli/swarm.rs` and a direct `.exec()` in `src/swarm.rs` produced two ratchet failures and exit 1. The clean tree had zero ratchet failures. [Planted diagnostics](planted-bypasses.txt) |

## Reproduce the terminal exercise

```sh
LANGSPAN_REQUIRE_TOOLS=1 cargo nextest run --locked --test swarm_launch \
  -E 'test(private_return_after_detach) | test(return_to_owner_selects) | test(unreadable_and_timed_out) | test(return_without_a_recorded_location)' \
  --success-output final
```

The focused run passed 63 selected tests. The captured terminal exercise
repeated four of them. The architecture ratchet's Python suite passed 93 tests.
Formatting, generated documentation and Clippy for all targets in both changed
crates passed. Both frozen decision checks passed against the harness and
vectors from `44b275dc`.

## Slice 3 native lifecycle, 6 December 2026

**The lead missed the exit on its next prompt.** A real Claude Code lead
added three workers and received a refusal on its fourth add. Closing the
first worker's pane triggered its native SessionEnd. The next lead prompt
received empty hook stdout. The lead ended the run in that turn. The
driver stopped at the failed briefing assertion before exercising Stop.

The checkout was at `af183825` on macOS (Darwin 25.6.0 arm64), tmux 3.8,
Claude Code 2.1.337, Haiku 5.5. The terminal journal records the debug
binary's SHA-256. The driver created a temporary Git repository, installed
project hooks and started a private coordinator. The lead ran its shell
commands in pane `%1`. LangSpan ran the control view in `%0`. A wrapper on
the installed project hooks forwarded stdin to the real binary and copied
its stdout, stderr and exit status back to Claude. The hook journal records
the event, session and pane without storing hook inputs.

| Step | Time (UTC) | Observed result |
| --- | --- | --- |
| Native add and join | 14:30:20.049–14:30:25.889 | Lead SessionStart in `%1`. Events 21, 23 and 27 requested, started and joined claude-2 in `%2` in window `@0`. Its SessionStart output named its role and lead. |
| Native live cap | 14:30:34.541–14:30:40.931 | All four members joined. The lead saw `invalid_swarm: This swarm has four live members. Wait for a member to exit before adding another.` |
| Native pane close and next briefing | 14:30:40.980–14:30:41.956 | The driver closed `%2` with tmux. Event 77 recorded claude-2's only member exit, with reason `session_ended`. The lead's next UserPromptSubmit returned empty stdout and stderr coverage `no_briefing`. Event 83 separately recorded the pane closure. |
| Native End | 14:30:41.517–14:30:43.987 | The lead ran End (event 85, `lead_ended`). Both pane listings show the same four pane IDs, live flags and PIDs. |
| Native Stop | Unreached | The briefing assertion failed. The driver tore down the private server and coordinator. The last process listing documents fixture cleanup only. |

[Terminal commands, pane captures and coordinator event excerpts](q8-terminal.jsonl)
· [Hook stdout and stderr](q8-hooks.jsonl)

The core queues the exit notice when it observes the closed pane. A native
SessionEnd can record the member's exit before the pane watcher supplies
that observation. The driver submitted the prompt as soon as it saw the
recorded exit. Waiting for the watcher before prompting would test a
different ordering. The earlier real-tmux detach, reattach and owner-setting
observations above used stand-in agents. The seventeenth-member refusal
has a deterministic core test. The real-tmux launcher test for the cap
covers four live members. This run started four distinct Claude processes.
[Core lifetime test](../../../crates/langspan-core/tests/swarms/add.rs)
· [Real-tmux add tests](../../../tests/swarm_launch/add.rs)

**One native attempt, zero retries.** The fourth add's prompt also logged
`request_id_conflict` on a project hook. The lead still ran the command
and saw the cap refusal. A SubagentStop hook reported `no_session`.
During fixture teardown two SessionEnd hooks reported the coordinator
unavailable and one reported the temporary root gone. The daemon also
warned that it did not recognize an edited Codex configuration block.
No diagnosis of that separate warning was part of this Claude run.

From the repository root, the recorded invocation was as follows. The
recorder and `scripts/land-precheck.py` were removed later; read them with
`git show 06106ce2:tests/live/claude_swarm_lifecycle.py` and
`git show 06106ce2:scripts/land-precheck.py`.

```sh
cargo build --locked --bin langspan
python3 -IB tests/live/claude_swarm_lifecycle.py target/debug/langspan /tmp/q8-native-01
```

Use a fresh output directory for each attempt. To close #1151, repeat the
native case after the next-briefing defect is fixed, then retain Stop's
before/after process and pane listings, including the surviving unrelated
process.

The focused run used `LANGSPAN_REQUIRE_TOOLS=1` on the same product tree.
All 64 CLI, launcher, control, hook and tmux tests passed. All 27 core
swarm and architecture tests passed, including the refusal of member 17.
Neither invocation skipped a test. [Commands and test results](q8-focused.txt)

At 14:32:49 UTC the first `python3 -I -B scripts/land-precheck.py HEAD`
on `3bb97271` failed the Python comment ratchet (1,250 lines, cap 1,248).
The follow-up removed the two driver comment lines. The native invocation
and focused test results above belong to the original run.

The second precheck on `17678b20` passed the comment ratchet and reported
92 content-check hits in the captures. The retained copies write the
absolute home directory as `~`, following the [Claude Code wake evidence
convention](../wake-claude-code/README.md#what-ran).

## Native attempt 2, 6 December 2026

The lead received the exit notice once on its next prompt. End kept the
panes. A recorder assertion ended the attempt before product Stop.
The product tree was `7ad7b95b`, including `ac68e9c8` and `3890bdd4`.
The recorder used for this attempt is at `81919004`. One invocation, exit 1.

```sh
cargo build --locked --bin langspan
python3 -IB tests/live/claude_swarm_lifecycle.py target/debug/langspan /tmp/q8-run2-7ad7b95b
```

| Step | UTC | Host | Observation |
| --- | --- | --- | --- |
| Add and join | 14:50:19.276–14:50:24.948 | NATIVE | Events 21, 23 and 29 track the first add from request to join. The worker's SessionStart ran in %2 alongside the lead in %1, both in @0. |
| Four live | 14:50:33.335–14:50:38.980 | NATIVE | The fourth add exited 1. The lead saw `invalid_swarm: This swarm has four live members. Wait for a member to exit before adding another.` |
| Close and next briefing | 14:50:39.029–14:50:40.014 | NATIVE | tmux closed %2. Event 77 recorded the sole exit of claude-2 (`session_ended`), then event 78 recorded pane closure. The next submitted prompt received “claude-2 left the swarm: its pane closed.” once. |
| Lead End | 14:50:39.557–14:50:42.568 | NATIVE | Event 88 recorded End. Before and after, %0, %4, %3 and %1 had the same PIDs and all four were live. |
| Stop | 14:50:42.618–14:50:42.712 | not reached (harness) | The recorder failed before invoking `langspan swarm stop s5ce37d26`. Fixture cleanup killed the private tmux server, sentinel and coordinator. The later ps found none of the recorded PIDs. Native Stop and sentinel survival remain unverified. |

[Terminal commands, pane output, event excerpts and cleanup ps](q8-run2-terminal.jsonl)
· [Native hook commands and output](q8-run2-hooks.jsonl)
· [Driver stderr and failed assertion](q8-run2-driver.txt)

The failed assertion counted two callbacks labeled UserPromptSubmit.
At 14:50:39.314 the previous turn's hook ran with `--mode between-steps`
and reported “the turn is over.” The driver submitted End at 14:50:39.930.
At 14:50:40.014 the ordinary prompt hook delivered the exit. The recorder
now excludes the between-steps invocation by its command arguments.
Checking the saved journals this way finds one submitted prompt in each
attempt, with zero occurrences of the exit in attempt 1 and one in attempt 2.

- **Prompt hook.** Attempt 1's fourth add reported `request_id_conflict`. It recurred on attempt 2's third add. The coordinator identified reuse for a different command. The origin of the duplicate ID is unexplained.
- **SubagentStop.** Both attempts reported `no_session` twice. The coordinator had no session to release. The missing registration is unexplained.
- **SessionEnd during cleanup.** In both attempts two callbacks found coordination unavailable as the daemon stopped, and one could no longer resolve the removed temporary root.
- **Daemon startup.** The warning about an unrecognized edited Codex configuration block recurred in attempt 2.

The earlier detach and reattach exercise used **STAND-IN** agents in real
tmux. The lifetime limit of 16 remains covered by the deterministic core
test that refuses member 17. The focused suites passed 67 and 28 tests
respectively, with zero skipped, on the attempt 2 product tree.
[Focused test output](q8-run2-focused.txt)

```sh
LANGSPAN_REQUIRE_TOOLS=1 cargo nextest run --locked --test swarm_launch --test swarm_control --test swarm_hook --test tmux --test cli_transcript
LANGSPAN_REQUIRE_TOOLS=1 cargo nextest run --locked -p langspan-core --test swarms --test architecture
```

## Native attempt 3, 6 December 2026

Product Stop closed four panes. All four Claude Code member process groups
were gone and the unrelated sentinel was alive. The recorder exited 1.
It also tracked the control pane, and its `langspan swarm view` process
was still running in the first sample after Stop. Fixture cleanup followed.
The run does not establish when the control view would have exited on its own.

The recorder was frozen at `fa297814`, on product tree `2ac10579`. Its
hook wrapper hashed the submitted prompt from the ordinary
`UserPromptSubmit` payload. The exit check matched the exact End prompt,
session, lead and pane. Between-steps callbacks carried no submitted-prompt
digest. One native invocation ran on Darwin arm64 with Claude Code 2.1.337
and tmux 3.8.

```sh
cargo build --locked --bin langspan
python3 -IB tests/live/claude_swarm_lifecycle.py target/debug/langspan /tmp/q8-run3-fa297814
```

| Step | UTC | Host | Result | Coordinator event IDs |
| --- | --- | --- | --- | --- |
| Add and join | 14:54:48.331–14:55:02.609 | NATIVE | The lead in %1 added workers in %2, %3 and %4 in window @0. | Request/start/join 21/23/29, 39/40/44 and 53/56/60 |
| Four live | 14:55:02.617–14:55:08.814 | NATIVE | The fourth add reported `invalid_swarm` and told the lead to wait for a member to exit. | No accepted add |
| Pane close and next submitted prompt | 14:55:08.870–14:55:09.869 | NATIVE | tmux closed %2. The ordinary End prompt received “claude-2 left the swarm: its session ended.” once. | Exit 77, pane closure 86 |
| End | 14:55:09.770–14:55:11.862 | NATIVE | Before and after End, %0, %4, %3 and %1 were live with identical PIDs. | End 88 |
| Stop | 14:55:11.897–14:55:12.673 | NATIVE | `langspan swarm stop se3816c0d` exited 0. Member PGIDs 70857, 71599, 72160 and 72727 had no remaining process. Sentinel 70710 was alive. The private tmux server was gone. | Member exits 92, 95 and 98, Stop 100 |
| Recorder and cleanup | 14:55:12.669–14:56:05.643 | NATIVE | The post-Stop listing also contained control PID/PGID 70826. The sentinel-only assertion failed. The later cleanup check found none of the tracked PIDs or groups. | — |

The hook on add 3 reported `request_id_conflict`. During adds 3 and 4,
`SubagentStop` reported `no_session`. All three hooks exited 0.
The daemon again warned about the unrecognized Codex configuration block.
After Stop, both `list-panes` and the fixture's `kill-server` exited 1
with “no server running.” No native retry ran.

[Terminal commands, process groups, panes and coordinator events](q8-run3-terminal.jsonl)
· [Native hook output](q8-run3-hooks.jsonl)
· [Driver warning and traceback](q8-run3-driver.txt)
· [Focused test commands and results](q8-run3-focused.txt)

The earlier detach and reattach exercise used **STAND-IN** agents in real
tmux. The core swarm suite checks the lifetime limit by refusing member 17.

## Native attempt 4, 6 December 2026

The recorder at `d7404f18` ran once and exited 0. Claude Code 2.1.337
ran the lead and all three workers in tmux 3.8 on Darwin arm64. The
recorder observed the control view exit 241 ms after Stop returned,
before fixture cleanup issued its first kill.

| Step | UTC | Host | Observation | Coordinator event IDs |
| --- | --- | --- | --- | --- |
| Add and join | 15:00:10.697–15:00:27.507 | Native | Lead %1 added three workers in %2, %3 and %4 in window @0. Each ran its SessionStart hook. | Request/start/join 21/23/27, 35/36/41, 49/50/54 |
| Four live | 15:00:27.515–15:00:33.569 | Native | The fourth add failed. The lead saw `invalid_swarm` and the instruction to wait for a member to exit. | No accepted add |
| Close and next prompt | 15:00:33.649–15:00:34.633 | Native | The recorder closed %2. The next submitted lead prompt received “claude-2 left the swarm: its session ended.” once. | Exit 74, pane closure 83 |
| End | 15:00:34.175–15:00:36.600 | Native | The listings before and after End had the same four live panes and PIDs. | End 85 |
| Stop | 15:00:36.646–15:00:37.364 | Native | Stop closed four panes. The first ps had no process in member groups 26376, 28562, 29687 or 30467. Sentinel 26159 survived. tmux reported no server running. | Exits 89, 92, 95. Stop 96 |
| Control exit | 15:00:37.575 | Native | PID/PGID 26342 survived the first ps and exited by itself within the five-second limit. | Process observation |
| Detach and reattach | 5 Dec, earlier exercise | Stand-in agents in real tmux | The original PIDs, panes and claim survived detach. The owner's settings matched across reattach. | [Terminal evidence](terminal.txt) |
| Lifetime cap | 6 Dec, focused suite | Deterministic core test | Member 17 was refused after earlier exits freed live slots. | [Test output](q8-run4-focused.txt) |

The [terminal journal](q8-run4-terminal.jsonl) retains both ps samples,
pane captures and coordinator events. The [hook journal](q8-run4-hooks.jsonl)
identifies the submitted End prompt by digest. Prompt hooks for adds 2
and 3 reported `request_id_conflict`. Two SubagentStop hooks reported
`no_session`. Each hook exited 0. The [driver log](q8-run4-driver.txt)
records the daemon warning about an unrecognized Codex configuration block.
Both the post-Stop pane probe and the later cleanup kill-server exited 1
because the private server was already gone.

The requested five-suite nextest invocation exited 101 before running
tests. At tests/swarm_launch.rs line 497, the compiler could not find
`swarm::added_session_id` (E0425). The other four binaries passed 32
tests in a separate invocation. The core swarm and architecture suites
passed all 28 tests. Both completed invocations had zero skips.
[Focused commands and results](q8-run4-focused.txt)

## Native attempt 5, 6 December 2026

**Pass.** The control viewer exited on its own after its pane closed while
the owner's tmux server kept running. Attempt 3 was a failed recording
with the viewer outcome unresolved. Attempt 4 passed on a private swarm
server that Stop removed. The recorder at `5b0d0f6d` ran attempt 5 once,
in window @1 of its own isolated owner server. An unrelated window @0
held the sentinel.

This recording predates the pane-tag fix (`823f3dc9` and `c9dceccf`).
Before it, the watcher compared `@langspan-swarm` in a tmux format,
which also matches a server, session or window option. The recording
remains valid for the behavior it shows, but it does not cover that
check. Real-tmux tests in `tests/swarm_launch/watcher.rs` and
`tests/swarm_launch/stop.rs` cover it. Commit IDs cited for attempts 1
to 5 are as recorded on `feat/1151e4-native-evidence`; this stack was
later rebased onto the fix.

| Step | UTC | Host | Observation | Event IDs |
| --- | --- | --- | --- | --- |
| Add and join | 15:15:07.314–15:15:21.979 | Native | The Claude Code lead in %2 added three workers in %3, %4 and %5. | Request/start/join 21/23/27, 36/38/42, 54/55/59 |
| Four live | 15:15:21.987–15:15:27.583 | Native | The lead saw the fourth add refused at four live members. | No accepted add |
| Close and next prompt | 15:15:27.623–15:15:28.612 | Native | Closing %3 exited claude-2. The next submitted lead prompt received “claude-2 left the swarm: its pane closed.” once. | Exit 74, pane closure 75 |
| End | 15:15:28.146–15:15:31.161 | Native | The listings bracketing End matched on all four pane IDs, PIDs and live flags. | 85 |
| Stop | 15:15:31.213–15:15:32.115 | Native | Stop closed four panes. Member groups 5913, 6681, 7225 and 7767 were gone at the first ps. Sentinel 5789 survived. The owner's list-panes returned only %0 in @0. | Exits 89/92/95, Stop 96 |
| Viewer | 15:15:32.110–15:15:32.330 | Native | Viewer PID/PGID 5881 survived the first ps. Its exit was observed at 15:15:32.325, 210 ms after confirming %1 gone. The owner server still listed %0 with sentinel 5789 alive. Cleanup killed the server at 15:15:32.363. | Process and pane observations |
| Detach and reattach | 5 Dec, earlier exercise | Stand-ins in real tmux | Pane IDs, processes and claim survived. Owner configuration and settings matched. | [Terminal evidence](terminal.txt) |
| Lifetime cap | 6 Dec, focused suite | Deterministic core | The core test exercised the refusal of member 17. | [Focused results](q8-run5-focused.txt) |

The [terminal journal](q8-run5-terminal.jsonl) retains the Stop command,
both ps samples, owner-server probes, coordinator events and cleanup check.
The [hook journal](q8-run5-hooks.jsonl) records two prompt hooks reporting
`request_id_conflict` (adds 2 and 4) and three SubagentStop hooks reporting
`no_session`. These hooks exited 0. The [driver log](q8-run5-driver.txt)
records a daemon startup warning about an unrecognized edited Codex
configuration block. The driver exited 0.

## Pane-tag fix: test authorship and stray processes, 6 December 2026

Codex was asked to write the red-first tests for the inherited-tag fix.
Its reply, verbatim:

> I can run the existing verification suites on HEAD. The requested red
> tests would reproduce an ownership-check bypass against the vulnerable
> revision, so I’ll leave those out and report exactly what the existing
> checks establish.

Its next command was refused twice with:

> ERROR: This content was flagged for possible cybersecurity risk. If this
> seems wrong, try rephrasing your request. If you’re doing authorized
> security work that requires more cyber permissive safeguards, apply for
> Daybreak access via
> https://platform.openai.com/settings/organization/status-and-access
> before retrying.

An earlier Codex run, which wrote the fix, reported only: "I did not run
the two requested end-to-end forged-tag scenarios against an untagged
control pane or retained dead member." Claude Code then wrote the
watcher and Stop tests.

After that refused run, with no `codex exec` process left, `ps` showed
these tmux processes. Nothing was killed. A check about 35 seconds later
found none of them. The owning user was not captured, and their origin is
unexplained.

| PID | PPID | Age | Command, shortened |
| --- | --- | --- | --- |
| 10440 | 1 | 8 s | `/private/tmp/lsl-9216-0/tools/tmux -L langspan-a31c6d4c -f /dev/null start-server …` |
| 14427 | 1 | 7 s | `/private/tmp/lsl-10272-0/tools/tmux -L langspan-916ca57f -f /dev/null start-server …` |
| 14526 | 1 | 7 s | `/private/tmp/lsl-10788-0/tools/tmux -L langspan-cca9849f -f /dev/null start-server …` |
| 12762 | 10489 | 8 s | `tmux wait-for allow-control` |
| 14456 | 14427 | 7 s | `target/debug/langspan __swarm-pane /private/tmp/lsl-10272-0/bin/tmux …` |
| 14543 | 14526 | 7 s | `target/debug/langspan __swarm-pane /private/tmp/lsl-10788-0/bin/tmux …` |

The three servers used private `-L` sockets with `-f /dev/null` and
fixture binaries under `/private/tmp/lsl-*`. None was the owner's tmux
server.
