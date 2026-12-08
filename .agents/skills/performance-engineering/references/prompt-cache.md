# The prompt cache

PAR-015 keeps what is already in a session's request from changing. A model
remembers nothing between turns, so each turn resends the whole stack: tools,
system prompt, project instructions and every message and file so far.

## How the cache works

- The next request is compared with the cached one from its first byte.
- A cache belongs to one model. The tools come first in the stack, so a change
  to them invalidates everything after them.
- An entry has a lifetime, restarted each time a turn reads it. A longer
  lifetime for subagents pays only if they would have idled anyway; a Claude
  Code team member is quoted as saying the savings are "nowhere near 12x".
- As reported, Codex keeps the cache indefinitely for logged-in users.

## Running a swarm

1. **Start the right model for each worker.** Don't switch a session's model
   with `/model`; the next turn reads none of the stack from cache. To use a
   stronger model for a hard bug, start a worker or subagent on it, as
   [lead and workers](../../multi-agent-scaling/references/lead-and-workers.md)
   describes.
2. **Don't compact out of nerves.** A compact replaces the conversation with a
   new summary, and nothing in it is cached.
   It pays off on a very large context, because later turns are lighter; it
   doesn't on a stack just rebuilt.
3. **Don't leave a lead idle for over an hour.** The next turn rereads the
   whole stack at full price. Claude Code compacts a large idle conversation
   shortly before the hour ends (the changelog line on screen says about 54
   minutes for 200K tokens or more). Better, end the session at a natural stop
   and start a fresh one from a short note.
4. **Don't connect an MCP server mid-session** unless its tools are deferred.
   With deferral, a tool loads when it is needed and the cache holds.
5. **Two old tips are out of date,** as reported for the 5.5 models and Fable
   5.1. An effort change is sent as a message in the conversation, so the
   stack under it stays. A `CLAUDE.md` edit doesn't bust the cache because
   Claude Code reads it once and keeps that version until clear, compact or
   restart.
6. **Look at your own number.** A lead that starts workers for the run should
   check `/usage` in Claude Code and `codex exec --json` before it blames a
   limit.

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
- **Let tools stay deferred.**

## Reporting token evidence

Report input, cache-read and cache-write tokens separately, with the model,
the host version and the number of cache misses. A single total hides the price difference. Reading a hook's
output on its own establishes what was injected, not what it cost.

Whether LangSpan's injections lower a session's cache hit rate is an open
question, not a claim. A with-and-without measurement is proposed and not yet
run.

## Failure modes

- A tool list or instruction text that changes while a session runs.
- A date, count or session ID placed before shared content.
- A compact after a restart, or a lunch-length idle lead.
- Reporting a hit rate without the misses, or one total token figure.
