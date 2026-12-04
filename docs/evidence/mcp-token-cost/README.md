# What LangSpan's MCP server costs a Claude Code session in input tokens

**Recorded:** 3 December 2026, Apple M6, 16 GB, macOS 27.2. Claude Code 2.1.336
run headless (`claude -p`) with its default model, `claude-opus-5-5`.
LangSpan 0.48.0 (the Homebrew build), which serves the same tool list as `main`
at `ec3b6f42` (`TOOL_NAMES` in `src/mcp.rs`; `docs/tables/mcp-tools/`). The skill is `src/skill.md` at that
commit, with the front matter `langspan install --skill` writes.
Sample: 51 runs, every one kept in [`runs.jsonl`](runs.jsonl): 48 in the main
batch, 3 for each of 16 cells, and 3 smoke runs made before it with the same
harness.

## Results

With Tool Search on, the Claude Code default, LangSpan's MCP tool list adds about
1,000 input tokens to every request. With Tool Search off they add about
51,000. Doing the same three tasks through the `langspan` CLI took about twice
the input tokens of the MCP path, with or without the skill, for two of the
three tasks.

### The MCP surface

`tools/list` from `langspan mcp` returns every tool in `TOOL_NAMES`: 70,907 bytes of compact JSON
(names 855 bytes, descriptions 34,629, input schemas 32,341, the rest
annotations and keys), and 494 bytes of server instructions. The largest tools
are `langspan_integrate_check` (4,473 bytes), `langspan_refactor` (4,328) and
`langspan_land` (4,075); the median is 1,237. On 25 November 2026 the list was
31,840 bytes ([benchmarks/mcp-tools](../../../benchmarks/mcp-tools/README.md)).

The token cost of that list is measured from the `idle` task, a session asked
only to reply "OK", so the first request is the whole cost:

| Arm | What the session loads | First request, median input tokens | Over `none` |
| --- | --- | ---: | ---: |
| `none` | no MCP server, no skill | 30,334 | |
| `skill` | the LangSpan skill in the project | 30,380 | +46 |
| `mcp` | the LangSpan MCP server, Tool Search on | 31,331 | +997 |
| `mcp_nosearch` | the LangSpan MCP server, `ENABLE_TOOL_SEARCH=false` | 81,367 | +51,033 |

With Tool Search on, Claude Code lists the tool names and loads a tool's
schema only when the agent asks for it. In the task runs, that `ToolSearch`
step and its answer added 729 to 1,505 tokens to the next request.

### The tasks

Each run had a fresh Git repository, a coordinator of its own, a registered
session `agent-a` for the agent, and a peer session `peer-b` that declared an
intent on `src/auth/session.ts` and held it with a lease renewed every 40
seconds ([`setup.sh`](setup.sh)). Every prompt starts "Your LangSpan session ID
is agent-a and the workspace ID is demo."

- `brief`: find out what other sessions are working on, in one sentence.
- `message`: send `peer-b` a given message, then reply DONE.
- `check`: before editing `src/auth/session.ts`, check whether the write would
  be held, and by whom.

Arms: `mcp` (only `mcp__langspan` allowed), `mcp_skill` (adds the skill and
`Skill`), `cli` (only `Bash(langspan *)` allowed, no MCP server) and
`cli_skill` (adds the skill and `Skill`). Input tokens are the sum, over every
request of the run, of uncached, cache-write and cache-read input tokens. The
cost is Claude Code's own list-price figure.

| Task | Arm | Runs | Graded OK | Input tokens, median (min–max) | First call, median | API calls, median | Cost USD, median |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| idle | none | 3 | 3 | 30,334 (30,331–33,062) | 30,334 | 1 | 0.075 |
| idle | skill | 3 | 3 | 30,380 (30,378–33,108) | 30,380 | 1 | 0.075 |
| idle | mcp | 3 | 3 | 31,331 (31,329–31,332) | 31,331 | 1 | 0.083 |
| idle | mcp_nosearch | 3 | 3 | 81,367 (81,364–84,093) | 81,367 | 1 | 0.651 |
| brief | mcp | 3 | 3 | 96,728 (96,554–97,568) | 31,389 | 3 | 0.114 |
| brief | mcp_skill | 3 | 3 | 96,878 (96,710–97,718) | 31,440 | 3 | 0.114 |
| brief | cli | 3 | 2 | 221,826 (172,563–222,830) | 30,393 | 7 | 0.153 |
| brief | cli_skill | 3 | 3 | 94,985 (94,159–102,343) | 30,444 | 3 | 0.105 |
| message | mcp | 3 | 3 | 96,535 (96,532–104,719) | 31,392 | 3 | 0.112 |
| message | mcp_skill | 3 | 3 | 104,860 (96,685–104,860) | 34,169 | 3 | 0.112 |
| message | cli | 3 | 3 | 192,787 (177,672–197,864) | 30,395 | 6 | 0.149 |
| message | cli_skill | 3 | 3 | 237,977 (236,957–254,248) | 30,446 | 7 | 0.176 |
| check | mcp | 3 | 3 | 104,134 (95,950–104,151) | 34,127 | 3 | 0.106 |
| check | mcp_skill | 3 | 3 | 96,100 (96,100–96,103) | 31,452 | 3 | 0.110 |
| check | cli | 3 | 3 | 197,471 (158,922–202,885) | 30,405 | 6 | 0.155 |
| check | cli_skill | 3 | 3 | 209,077 (197,799–213,244) | 30,456 | 6 | 0.183 |

The three smoke runs (`check` in `mcp`, `mcp_skill` and `cli_skill`) used
95,985, 96,121 and 198,676 input tokens.

### What the agents did

- **MCP, all 24 runs:** the same three requests: `ToolSearch` for the one tool,
  the tool call, the answer. Adding the skill changed no tool call.
- **CLI, most runs:** `langspan --help`, then one to three `grep`s of the help
  for the command, sometimes a read of the help that Claude Code had saved to a
  file because it was long. Then the command. `langspan brief` and
  `langspan message` refused the first call without `--request-id`; the agent
  added one and called again. Each extra request resends the whole context, so
  three or four extra requests roughly doubled the input tokens.
- **CLI with the skill, `brief`:** all three runs read the skill and then ran
  `langspan status`, which needs no request ID: 3 requests, the cheapest arm.
  The skill names `langspan brief SESSION`; the agents chose `status` anyway.
  For `message` and `check` the skill names no command, and the agents read
  the help as without it.
- **Graded misses:** one, `brief-cli-2`. After `langspan brief` refused for
  lack of a request ID, the agent ran `langspan recap demo` and named `peer-b`
  and its file but not its task line, which the grader requires.

## Recommendation

**Keep the MCP server as it is for Claude Code.** No decision changes, so this
proposes no ADR change.

- With Tool Search on, the whole tool list costs about 1,000 tokens a request,
  3% of the 30,000 Claude Code spends with no LangSpan at all. Trimming tools
  could save part of that 1,000.
- The CLI path cost about twice the input tokens for `message` and `check`.
  The agent has to find the command in a long help text, and mutations refuse
  a first call without `--request-id`. Making the CLI the default would raise
  the cost of these tasks, not lower it.
- Shipping the skill with the MCP server changed nothing measured here: the
  same calls, the same answers, about 50 tokens more. These tasks named
  LangSpan, so they do not test whether the skill makes an agent turn to
  LangSpan unprompted, which is the information-it-cannot-see case.
- The 51,000-token figure is what any host that loads every schema up front
  pays on every request. That is close to the 59,000 tokens a November 2026 video reported, not verified here,
  for GitHub's MCP server. Which of LangSpan's other hosts defer tool schemas was
  not measured.

## Not shown

- **Other hosts.** Claude Code only. Codex, Cursor, Antigravity and Hermes
  were not run; whether they defer schemas decides whether they pay about
  1,000 or about 51,000 tokens a request.
- **Real sessions.** No hooks ran, so no briefing or source index was injected,
  and the agent's session was registered by the harness. A hooked session
  starts larger and may answer `brief` without any tool.
- **Longer sessions.** Each run is one short task. The per-request surface cost
  repeats on every request of a long session; the CLI's help-reading cost is
  paid once per command the agent has not yet learned.
- **Variance.** Three runs a cell, one model. The first request varied by
  about 2,700 tokens between otherwise identical runs (30,331 and 33,062 in
  `idle`/`none`), so differences smaller than that between cells mean little.
- **Tokenizer counts offline.** The figures are what the API reported for the
  requests Claude Code sent, not a tokenizer applied to the tool list.
- **The `--tools hooked` list.** Not measured; it leaves out the bookkeeping tools the hooks call.

## Reproduce

```sh
claude --version          # signed in; the runs use your account
WORK=/tmp/lsm python3 -I measure.py OUT SKILL.md 3 idle:none idle:skill idle:mcp idle:mcp_nosearch \
  brief:mcp brief:cli brief:cli_skill brief:mcp_skill message:mcp message:cli message:cli_skill \
  message:mcp_skill check:mcp check:cli check:cli_skill check:mcp_skill
python3 -I summarize.py OUT/runs.jsonl
```

`SKILL.md` is `src/skill.md` behind the front matter `langspan install --skill`
writes. Each run calls [`setup.sh`](setup.sh) and [`teardown.sh`](teardown.sh),
uses `--setting-sources project` and `--strict-mcp-config` so the user's own
settings, hooks, plugins and MCP servers stay out, and appends one row to
`runs.jsonl` whether or not it succeeded. Raw event streams were not kept in
the repository; `runs.jsonl` has each run's tool calls (arguments cut at 200
characters) and the first 300 characters of the answer, with local paths
replaced by `$RUN`, `$TMP` and `~`.
