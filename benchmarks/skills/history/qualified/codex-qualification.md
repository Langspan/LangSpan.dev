# Codex native qualification

The scripts named here are in Git history at commit `cc76ecdaf865a8d863ac21afc47f0c5c108ee401`.

On the installed Codex CLI 0.172.0, setting `agents.enabled=false` and disabling `multi_agent_v2` removed native collaboration tools from the advertised schema. The native router then rejected a direct `collaboration.spawn_agent` call as unsupported before a child thread existed. The earlier feature-disable flags alone still advertised the tool and created a child. The current Codex configuration schema explains that an enabled V2 setting takes precedence over `agents.enabled`. [Configuration schema](https://developers.openai.com/codex/config-schema.json)

The control ran the installed binary against a scripted loopback Responses peer using a fresh host home and no provider credentials. Its first request captured the native inventory before the peer supplied a tool call. The peer failed closed on missing, additional or duplicate tools. This inventory check belongs to the qualification fixture; the disabled agent policy belongs to the native router. The number of new session journals supplies an independent observation after dispatch. The ordinary positive control retained thread persistence because an ephemeral host can reject a valid spawn simply for lack of a stored parent rollout.

| Interface | Native tool schema | Direct spawn request | Native session journals | Rust evidence |
|---|---|---|---:|---|
| Autonomous exec with previous feature flags | Advertised spawn | Created child | 2 | Separate positive control |
| Autonomous exec with agent policy disabled | Six expected tools, no collaboration namespace | Router refused | 1 | Exact checkout edit and one passing historical Rust test |
| Interactive CLI with the same agent policy | Same six tools in a genuine controlling PTY | Router refused | 1 | Dispatch only |

The autonomous host exposed its regular JavaScript dispatcher and shell. A scripted use of that dispatcher found no nested spawn or followup method. Its shell edited the designated Rust test file, ran the actual historical test to exit 0, and returned one passing case. Within the same shell command it checked the absence of Git history and denied a read and write outside the workspace and a connection to a live loopback listener. The trusted controller compared the file's final bytes and verified that the protected marker and mount inventory remained intact. These observations concern this binary, configuration and fixed set of mounts.

## What the usage meter covers

The local fixture supplied known synthetic usage, with zero paid requests. The cap in the following table was enforced by the controller at admission of the second request. The installed `codex exec` interface exposes no native per-session maximum-turn, token or dollar limit. Its argument parser rejected `--max-turns`, `--max-tokens` and `--max-budget-usd` in offline help probes. The normal positive control received completed envelopes reporting 14 and 28 tokens.

| Stop condition | Completed synthetic usage | Final `turn.completed` usage | Last persisted usage | CLI exit |
|---|---:|---:|---:|---:|
| Ordinary completion | 42 | 42 | 42 | 0 |
| One-round admission cap | 14 | Missing | 14 | 1 |
| SIGINT with second request outstanding | 14 | Missing | 14 | 1 |
| SIGKILL with second request outstanding | 14 | Missing | 14 | −9 |

The fixture knows that it generated no second completion in the three stopped cases. A real provider can incur costs before a final usage envelope reaches the host. Consequently the last journal count is a lower bound for an interrupted live turn. A native terminal usage total can support completed-turn token accounting. Full-run cost or token comparisons that include capped, failed or interrupted attempts still require an independent authoritative usage source. These controls do not provide dollar totals, qualify interactive usage accounting, or retroactively change the earlier TUI observation.

## Running the controls

Run `python3 -B benchmarks/skills/history/qualified/codex_qualification.py` on macOS with the installed binary and cached crates. It stages the historical source, creates and detaches a temporary volume, uses only its local scripted responses, and prints an aggregate receipt. The separate inventory unit controls run with `python3 -B benchmarks/skills/history/qualified/test_codex_qualification.py`. [Retained receipt](controls/codex-native.json)

For an authorized native exec, the `prepared()` context in `codex_session.py` exposes the same CLI arguments, environment and historical working directory. An optional link to the caller's auth file lives in the private host configuration outside the tool filesystem. The caller supplies the prompt on stdin, owns the time and spend policy, and collects the patch inside the context before the volume detaches. Recheck the binary fingerprint and inventory when changing host versions or provider configurations. A startup feature listing, a reminder in the prompt, and an observer that sees a child after creation each establish less than the direct router refusal exercised here.
