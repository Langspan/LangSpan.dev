# The prompt cache

PAR-015 keeps what is already in a session's request from changing. A model
remembers nothing between turns, so each turn resends the whole stack: tools,
system prompt, project instructions and every message and file so far. The
provider caches the start of the last request. The figures below are as the
video reports them (SRC-011, a made-up Tuesday rebuilt on a test app, Claude
Code and Codex versions on screen). They are not LangSpan results.

## How the cache works

- The next request is compared with the cached one from its first byte.
  Everything before the first difference is read from cache, at about 1/20 of
  the normal input price on Sonnet and Opus. Everything after it is processed
  again at full price and written back, and a write costs a little more than
  plain input (1.25x on the video's price key).
- A cache belongs to one model. The tools come first in the stack, so a change
  to them invalidates everything after them.
- An entry has a lifetime, restarted each time a turn reads it. As reported,
  Claude Code on a subscription asks for one hour on the main conversation and
  five minutes for subagents. A one-hour write costs about twice the normal
  price, so a longer lifetime for subagents pays only if they would have idled
  anyway; a Claude Code team member is quoted as saying the savings are
  "nowhere near 12x".
- As reported, Codex keeps the cache indefinitely for logged-in users. That
  fixes only the clock: a model switch or a compact still changes something
  low in the stack.
- How a plan counts cached tokens isn't published. The video notes only that
  Codex's credit table charges 1/20 for cached input.

## Running a swarm

These apply to every lead and worker we run (PAR-011, PAR-015).

1. **Start the right model for each worker.** Don't switch a session's model
   with `/model`; the next turn reads none of the stack from cache. In the
   video's test that turn cost 9.5 times the one before in Codex and about 5
   times in Claude Code (switching to a model half the price), and switching
   back recovered only 79% (Claude Code) and 67% (Codex). To use a stronger
   model for a hard bug, start a worker or subagent on it, as
   [lead and workers](../../multi-agent-scaling/references/lead-and-workers.md)
   describes.
2. **Don't compact out of nerves.** A compact replaces the conversation with a
   new summary, and nothing in it is cached. In the test the turn after one
   read 41% from cache (97% before) and cost about 9 times the turn before.
   It pays off on a very large context, because later turns are lighter; it
   doesn't on a stack just rebuilt.
3. **Don't leave a lead idle for over an hour.** The next turn rereads the
   whole stack at full price. Claude Code compacts a large idle conversation
   shortly before the hour ends (the changelog line on screen says about 54
   minutes for 200K tokens or more). Better, end the session at a natural stop
   and start a fresh one from a short note.
4. **Don't connect an MCP server mid-session** unless its tools are deferred.
   Tools load first, so a new tool list changes everything after it. With
   deferral, a tool loads when it is needed and the cache holds.
5. **Two old tips are out of date,** as reported for the 5.5 models and Fable
   5.1. An effort change is sent as a message in the conversation, so the
   stack under it stays. A `CLAUDE.md` edit doesn't bust the cache because
   Claude Code reads it once and keeps that version until clear, compact or
   restart; the cost is that an edit takes effect only in a new session.
6. **Look at your own number.** `/usage` in Claude Code has a prompt-cache
   line: requests, the share of input tokens read from cache, misses and, in
   newer versions, a likely cause for each. `codex exec --json` prints
   `cached_input_tokens` with each `turn.completed` usage object. A lead that
   starts workers for the run should read both before it blames a limit.

## What LangSpan injects

LangSpan puts context into sessions: hook `additionalContext` on prompts and
tool calls, SessionStart briefings, the MCP tool list and the server's
instructions. Anything it injects must leave everything earlier in the stack
unchanged.

- **Append only.** A briefing arrives as new content at the end of the
  conversation. Never rewrite, reorder or remove an earlier message, a
  previous briefing included.
- **Keep the MCP tool list and server instructions byte-stable within a
  session.** The same names, descriptions and schemas in the same order, for
  every request. Any change that depends on state, such as a tool that
  appears when a lease is held, belongs in an injected message instead.
- **Keep volatile values out of stable prefixes.** Dates, session IDs, counts
  and timestamps go after the shared part, not in the instructions or the tool
  text. Cloudflare's AI code reviewer is the reported example: a date and the
  repo path sat in the block of instructions every review shared, so the
  cache stopped at that line. After the changing lines moved behind the shared
  part, first-request cache hits rose from 14 to 26% to 91 to 99.5% across
  five agents, and with other fixes a review fell from $2.43 to $0.77. These
  are Cloudflare's figures for its reviewer, not ours.
- **Let tools stay deferred.** The existing
  [MCP token cost](../../../../docs/evidence/mcp-token-cost/README.md) record
  measures what the tool list adds with Tool Search on and off, and the
  [#624 overhead run](../../../../docs/evidence/token-overhead-624/README.md)
  reports cache-read tokens per session. Neither measures whether LangSpan's
  injections change a session's cache hit rate.

## Reporting token evidence

Report input, cache-read and cache-write tokens separately, with the model,
the host version and the number of cache misses. The #624 record already
splits them; a single total hides the price difference. Reading a hook's
output on its own establishes what was injected, not what it cost.

Whether LangSpan's injections lower a session's cache hit rate is an open
question, not a claim. A with-and-without measurement is proposed and not yet
run.

## Failure modes

- A tool list or instruction text that changes while a session runs.
- A date, count or session ID placed before shared content.
- A mid-run model switch used as a ladder.
- A compact after a restart, or a lunch-length idle lead.
- Reporting a hit rate without the misses, or one total token figure.
