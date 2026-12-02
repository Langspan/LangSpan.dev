# Guided setup in a fresh Codex checkout

On 2 December 2026, the debug build for issue #1036 ran in a terminal on
macOS with Codex CLI 0.172.0. The temporary Git checkout had one empty
commit. The temporary home had Claude Code and Codex directories, no
LangSpan configuration and access to the existing Codex sign-in.

1. Started the interactive guide with `langspan --home DIR`, selected
   Connect my coding agents, chose only Codex, reviewed the paths and
   confirmed. The explicit home kept the coordinator separate from the
   login service. The guide reported configuration written and both live
   checks pending.
2. Started a fresh `codex exec` session from the checkout with no tool
   calls. Reopened the guide there. It showed the hook had arrived and MCP
   verification was pending.
3. Started a second fresh Codex session in the same checkout and asked who
   was working there. Codex called `langspan_brief` using the session ID
   from its startup hook. Reopening the guide showed both checks complete.

[Guide output](guide.txt) retains the three status lines at each step.
[Codex events](calls.jsonl) retain the server, tool and status fields from
the native client's JSON stream. The two sessions used read-only shell
sandboxing. For this headless test, the six generated hooks were reviewed
before allowing them with `--dangerously-bypass-hook-trust` for each
invocation. Only the second invocation preapproved the MCP briefing tool.
The interactive Codex approval screen and login-service startup were outside
this run.
