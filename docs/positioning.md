# Product positioning

The public messaging contract for LangSpan, updated 15 December 2026.
Use it for the website, GitHub About descriptions, READMEs, organization profile,
and public project references. The [mission](mission.md) owns the product hypothesis.
[Implementation status](IMPLEMENTATION_STATUS.md), the published release, and
retained evidence determine which capabilities and outcomes can be claimed.

## Message hierarchy

- **Category:** The shipping layer for AI coding agents.
- **Customer-facing hero:** Your agents write code faster. Get working software to customers sooner.
- **Pain:** Three agents said “done.” Your customer is still waiting.
- **What it does:** LangSpan coordinates agents and subagents, catches conflicting edits early, keeps commits attributable, and tests their combined changes before they land.
- **Business reason to care:** AI-generated code has no customer value until it becomes working software. LangSpan aims to reduce the gap between parallel coding and a checked, releasable result.
- **Developer explanation:** Keep your existing coding agents, Git and CI. LangSpan links their work as they edit, checks the combined tree, and helps move accepted changes toward release.
- **Investor analogy:** Air traffic control for AI coding agents. The analogy describes coordination, not production deployment.
- **Short tagline:** The shipping layer for AI coding agents.
- **Four-part story (owner-approved, decision D8):** One TUI; also fully headless; also a status bar in your own harness; all powered by WCP. MCP connects agents to tools; WCP connects agents to each other.

The README opens with the problem (agents finish their parts, but the combined change isn't ready to land), says "one checkout" before any mention of worktrees, names WCP as the mechanism behind a refused conflicting write and a paused breaking change, then gives the four-part story and the recording, captioned "Product demo", including the beat where an agent pauses on a breaking change. "Works inside Claude Code" and "Powered by WCP" follow: plain English first, the protocol term second. The README lists only the hosts LangSpan supports (Claude Code, Codex, Grok Build and Antigravity); each host's caveats stay in `docs/hosts/`. Each README section of the story has an entry in [`claims.json`](claims.json) with a reproduce command (`readme-powered-by-wcp` and the headless and status-bar entries); the K1 re-baseline owns that file and registers the two story sentences. The README names no lead agent in 0.63.0. Each README sentence that quotes a benchmark figure names its `k1-*` claim id and the dated build it measured; it never presents those figures as the current build's. Where copy describes the status bar, name the setups that ship: Claude Code's status line and a shell prompt. The main terminal screens, onboarding and the status bar use plain English; Enter opens the detail drawer, which shows the protocol fields (such as `lease`, `handoff` and `SEMANTIC_CONFLICT`). The README, docs and website may say "powered by WCP". The [protocol page](wcp.md) points at the [v0.1 specification](../spec/wcp/v0.1/spec.md).

**Shipping** means getting agent-produced changes integrated, checked, and ready to release. LangSpan is not a deployment provider, CI replacement, production runtime, or a guarantee that customers receive a feature sooner. Existing release automation and deployment systems finish delivery.

Do not headline “Your agents. On the same page,” “Run agents in parallel. Build as a team,” or “The open-source coordination layer.” Those describe an earlier, narrower product identity. Coordination is the mechanism; more working software from an existing AI and engineering investment is the outcome to test.

## The problem and the layer

A coding agent can finish its assigned code while leaving its feature unshippable. Work from independent agents must still agree, pass the same checks, and be included in a release. That is why customer value—not the count of agent-completed tasks—is the point of the product.

Worktrees isolate checkout contents, not the meaning of changes. One agent
can rename a function while another adds a caller using its old name. The
branches can merge without a textual conflict and fail the combined checks.
Shared notes can help, but agents must maintain them and read them at the
right time. Manual updates make people carry context between sessions.

LangSpan complements agents, Git, branches, worktrees and review. It is not a
replacement for them or a general-purpose agent orchestrator. It brings
relevant briefings into supported events, checks supported local edits,
tracks session-attributed changes and records check evidence against an exact
tree. People choose priorities and review the result.

The terminal interface lets an owner pick a lead and up to three other
agents, then opens each agent's own interface in a `tmux` pane. Version
0.52.0 ships the launcher for Claude Code and Codex. The lead plans and
delegates the work; LangSpan coordinates edits, messages and the task
ledger. See [starting a swarm](usage/start-a-swarm.md) and the retained
[Claude Code keyboard recordings](evidence/swarm-claude-code/README.md).
Keep this separate from issue dispatch and from unshipped additions to
the launcher.

The [technical guide](https://langspan.dev/technical.html) includes a clean
Git merge that fails a combined check. Its briefing-assisted recovery is an
illustration, not an observed customer outcome.

## Glossary

| Term | Meaning |
| --- | --- |
| harness | The tool that runs an agent, such as Claude Code, Codex, Cursor CLI or Antigravity. |
| agent | One running instance of a coding agent. |
| swarm | The agents you start together on one task. |
| lead | The agent you give the task to. |
| briefing | A summary LangSpan gives an agent about relevant work in other sessions. |
| held edit | An edit a hook stops or delays because another session holds the file. |
| task ledger | A swarm's record of its tasks: who has each one and the evidence for its status. |
| landing | The process of checking the combined changes and pushing them to the target branch once they pass. |

Avoid "hive mind" because each agent keeps its own harness and context. Avoid calling LangSpan an "orchestrator" because the lead orchestrates the work and LangSpan coordinates it.

## Semantic awareness within coordination

The coordination layer uses source relationships as well as file activity.
The v0.2.0 local Tree-sitter index extracts definitions, name mentions,
imports and signatures from Rust, Python, TypeScript/JavaScript, Go, Java, C#, C, Ruby, PHP, C++, Kotlin and Swift.
It matches names, not resolved scopes, types or imports. Interface notices
can cross linked worktrees on the same machine, including relevant
uncommitted exported signatures. Related sessions can receive a notice at
their next prompt. Supported Claude Code and Codex writes can receive
advisory context about a changed function's argument count with the tool
result, without an edit refusal on that basis.

Earlier product illustrations use a signature change, not an inferred rename.
The [released-binary fixture](https://github.com/Langspan/langspan.github.io/blob/main/review/source-awareness-proof.mjs)
uses constructed hook events, real Git and the local coordinator, without a
live model. On 30 November 2026, in ten completed private-signature trials with
Claude Code on one Mac (`a32d7bb5`, two or five agents), all 25 callers heard
about the change before their first relevant post-change write. One still wrote
the old call. An eleventh attempt stopped during setup.
[Interface-notice study](evidence/k1-told-first-calls/README.md).
Neither evidence type proves reduced customer delivery time.

Use the four-part architecture to explain the responsibilities: existing
agent execution, semantic awareness, coordination, and verification and
integration. The middle two belong to LangSpan; checks bind to exact Git
trees. Semantic awareness is a mechanism, not a new product category.
[Source index](adr/0008-derived-source-index.md) and
[argument-count alerts](adr/0029-break-alerts-at-write-time.md) document the
current limits. Rename and removal alerts and linked-worktree semantic notices ship in
v0.2.0. Same-count type/order checks remain roadmap work; cross-machine
symbol publication is not a released capability. See
[B10](https://github.com/Langspan/LangSpan.dev/issues/29) and
[C7](https://github.com/Langspan/LangSpan.dev/issues/44).

## Claim boundaries

- The coordinator, hooks, CLI, MCP, terminal interface and SQLite run locally.
  The terminal interface starts and controls swarms. The browser dashboard
  is retired. No LangSpan hosted account is required. The released
  `langspan setup` command connects detected hosts, starts the coordinator
  and installs a login service where supported. The install script, the
  Homebrew tap and the npm package are published.
- Remote awareness is opt-in through Git metadata publications. Source
  contents are excluded from these publications; task text requires its own
  opt-in. This does not describe the coding-agent provider's data handling.
  Remote activity is advisory and never locks another machine's files.
- Supported local holds are scoped and temporary. Writes outside hooks and
  late host-approved edits can bypass them. Host permissions remain
  authoritative. A hold does not establish cross-file semantic compatibility.
- Refusals for stale source, active overlaps and unsafe commit requests have
  different purposes. An agent can reread, retry or choose another task.
  Waiting on an active edit hold is an opt-in workspace policy, off by
  default: a wait lasts at most part of one hook call and admits only an
  unchanged file. Do not promise an edit queue or that waiting reduces stops;
  see [B28: coordination policy](https://github.com/Langspan/LangSpan.dev/issues/171).
- Native Claude Code and Codex observations, real two-machine briefing delivery,
  scripted coordinator tests, and authored illustrations are different kinds
  of evidence. Cursor CLI has a retained real-host run, but the Cursor editor
  has not been verified. Antigravity CLI and Hermes also have host-specific
  evidence with documented limits. Read [current host availability](reference-overview.md#current-availability)
  before naming supported hosts. Gemini CLI support was removed. The 5+5
  topology is illustrative, not a scale test.
- The goal is more **accepted, releasable software per unit of engineering investment**,
  with less avoidable repair and fewer delivery delays. This is a hypothesis,
  not a measured increase in customer value or ROI. Track time to accepted change,
  human repair and review minutes, cost per accepted change, and time from
  integration to tagged release in equivalent real-team workflows.
  [External field study](https://github.com/Langspan/LangSpan.dev/issues/934)
  and [cost comparison](https://github.com/Langspan/LangSpan.dev/issues/935)
  require evidence. Do not claim LangSpan saves tokens. On 30 November 2026,
  ten Claude Code agents on one Mac shared a checkout for a private-signature
  task (`7a7a57da`, five trials per setup). Both setups passed every first
  build. Per accepted task, LangSpan used 327,102 tokens against 182,492
  without it, including repair. [Trial results](evidence/k1-shared-checkout-n10/README.md).
- The current core is Apache-2.0. Do not announce enterprise features, a
  hosted service, a pricing commitment, or unshipped roadmap work. Say
  "open source"; make no promise about what stays free
  ([ADR 0057](adr/0057-open-core-and-an-optional-team-layer.md)).

## Public entry points

- [Product website](https://langspan.dev/) — the shipping-layer category, customer pain, installed product, working examples, and proof.
- [How it works](https://langspan.dev/#how-it-works) — coordinated edits, messages, integration gates and releases, with each example attributed to its evidence type.
- [Recorded evidence](https://langspan.dev/#proof) — supported local behavior and the token costs observed in the November 2026 trials.
- [First-run setup](https://langspan.dev/#onboarding) — native onboarding preview, distinct from live agent handshakes.
- [Terminal workspace](usage/the-live-dashboard.md#watch-from-a-terminal) for agent progress, file activity and waits.
- [Latest stable release](https://github.com/Langspan/LangSpan.dev/releases/latest) — installation and release notes, separate from planned work on `trunk`.

Keep release tags and branch names in screenshots, docs and tests where they are actual data. Avoid representing archived demos or prototype metrics as current performance.
