# Hermes agent 0.23.5: captured hook events

Captured on 28 November 2026 from real headless runs of the Hermes agent
v0.23.5 (`hermes chat --accept-hooks -t file,terminal -Q --oneshot`, macOS),
installed from tag `v0.23.5` of `NousResearch/hermes-agent`, with a local
model (Qwen2.5-3B-Instruct Q4_K_M, served by `llama-server` on loopback
with a 64K context). The hooks were the ones `langspan install --hosts hermes
--apply` writes, run with `LANGSPAN_CAPTURE_DIR` set, which saves each event
as the hook received it. The repository was a throwaway Git repository with
`calc.py`, `src/parser.rs` and `README.md`. Another session, `alice`, held
`src/parser.rs` through `langspan admit` for the whole run, and later
changed `calc.py` through `langspan admit` and `langspan complete`.

Session `...a1` is one run; session `...b1` is a run that only read
`calc.py`, resumed twice with `--resume` after `alice` changed the file.

| File | Event |
| --- | --- |
| `first-turn.json` | `pre_llm_call` of a new session's first turn (`is_first_turn` true) |
| `post-read.json` | `post_tool_call` for `read_file` of `calc.py` |
| `pre-patch.json` | `pre_tool_call` for `patch` in replace mode on `calc.py` |
| `post-patch.json` | Its `post_tool_call` (`status` `ok`) |
| `pre-terminal.json` | `pre_tool_call` for `terminal` `git status --short` |
| `post-terminal.json` | Its `post_tool_call` |
| `pre-write.json` | `pre_tool_call` for `write_file` of `src/parser.rs`, held by `alice` |
| `post-write-blocked.json` | Its `post_tool_call` after LangSpan's block: `status` `blocked`, `error_type` `plugin_block`, and LangSpan's reason as `error_message` |
| `session-finalize.json` | `on_session_finalize` at exit (`reason` `cli_close`) |
| `resume-post-read.json` | Session `...b1`: `post_tool_call` for `read_file` of `calc.py` |
| `resume-turn.json` | Its first resumed turn's `pre_llm_call` (`is_first_turn` false) |
| `resume-pre-patch-stale.json` | `pre_tool_call` for `patch` on `calc.py` after `alice`'s change |
| `resume-post-patch-blocked.json` | Its `post_tool_call` after LangSpan's stale-source block |
| `retry-pre-patch.json` | The second resumed turn's `pre_tool_call` for the same patch |
| `retry-post-patch.json` | Its `post_tool_call` (`status` `ok`) |

What the run showed:

- `pre_llm_call` fires once per user turn, not before each model call of
  the turn. Its `context` reply was appended to the user message as the
  model received it (read from the host's session record).
- A `post_tool_call` follows a blocked call too, with `status` `blocked`.
- The session ID is `local-` and 64 hex digits; it is within LangSpan's ID
  grammar, so the session is `hermes.local-...`.
- `hermes chat` runs the agent, and so every hook, in the host's gateway
  process. The `cwd` field is that process's directory, not the session's:
  a session started in a second repository reported the first one's
  directory. [ADR 0053](../../docs/adr/0053-hermes-agent-adapter.md#what-a-real-run-showed)
  says what this means.

Changes from the raw events, and nothing else:

- The repository path is `/work/repo`.
- The two session IDs are fixed fake values, `local-` and 62 zeros followed
  by `a1` or `b1`, also where `turn_id` and `api_request_id` embed them.
- `sender_id` is `uid:1000`.

Prompts, model name, tool names, arguments, tool-call IDs, results and error
text are as the Hermes agent sent them.
