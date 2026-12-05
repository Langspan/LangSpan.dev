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
