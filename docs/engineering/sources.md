# Engineering knowledge sources

Where each principle in the [catalog](catalog.md) came from, and what LangSpan
decided about each outside resource. Figures that a source reports are
quoted as reported; LangSpan hasn't verified them, and none of them is a
LangSpan result or target.

## Registry

| ID | Source | Date | Status |
| --- | --- | --- | --- |
| SRC-001 | The Hype Kevin, [Your agent built the menu. It works, and it still feels cheap](https://www.tiktok.com/@thehypekevin/video/7697499063817604373), and Emil Kowalski's [design engineering skills](https://github.com/emilkowalski/skills) | 17 October 2026; skills reread 4 December 2026 | Transcript supplied by the owner. DES-001 to DES-020 and the motion defaults. Skills reread at commit `f2a50de0`. Since October they exempt modals, drawers, sheets and toasts from the 300 ms limit, drop the advice to mirror the curve on a reversible transition, and add `choreograph`, whose exits are simultaneous, shorter, simpler and leave the way they came. The owner adopted these on 4 December 2026 as the [interaction design](../engineering-standard.md#interaction-design) rules: one ease-out curve, `cubic-bezier(0.23, 1, 0.32, 1)`, for entering and exiting, and no ease-in. |
| SRC-002 | The Hype Kevin, [Your coding agent can take on bigger goals than the ones you give it](https://www.tiktok.com/@thehypekevin/video/7713729989119675655), with Lauren Tan's examples | 29 November 2026 | Transcript supplied by the owner. EXE-001 to EXE-010 and the four prompts. |
| SRC-003 | Vineer, [12 words that change how you build software](https://x.com/vineerpasam/status/2128435023389081741), from [Lauren Tan's original list](https://x.com/poteto/status/2128224903812006072) | 2–3 December 2026 | Card descriptions supplied by the owner. UX-001 to UX-008, SYS-001 to SYS-003 and VER-001. |
| SRC-004 | The Hype Kevin, [Your agent's tests go green, but it can change a test until it passes](https://www.tiktok.com/@thehypekevin/video/7713281586984209672) | 28 November 2026 | Transcript supplied by the owner. VER-002 to VER-011. |
| SRC-005 | Anthropic, [Solving code review at Anthropic](https://claude.dev/blog/solving-code-review-at-anthropic) | Before December 2026 | Primary article checked 3 December 2026. REV-001 to REV-009. Its internal figures remain author-reported. |
| SRC-006 | Tuan Le, [the storytelling framework](https://x.com/tuanle/status/2127094045239566601) | Before December 2026 | From an earlier discussion. STO-001. Recheck the original before formal attribution. |
| SRC-007 | Vineer, [an additional post](https://x.com/vineerpasam/status/2128536866387636702) | Before December 2026 | Content not retrieved. Nothing extracted. |
| SRC-008 | The Hype Kevin, [How many AI agents are too many?](https://www.tiktok.com/@thehypekevin/video/7714734133590641927) | 2 December 2026 | Transcript supplied by the owner. PAR-001 to PAR-013. |
| SRC-009 | DeepSeek Harness team (written by Yujia Qiao), [Exploring Super-agent Design: Towards a More Autonomous Agent System](https://x.com/deepseekharness/status/2116857257245987236), with the [dsh-superagent-prototype](https://github.com/deepseek-ai/dsh-superagent-prototype) repository | 31 October 2026 (Chinese), 1 November 2026 (English on X) | Primary source. X didn't serve the article to an automated reader, so the English text was read on 3 December 2026 from a [verbatim copy](https://github.com/yu-iskw/agent-works/issues/184) that calls it a machine translation; the author calls the X version official. Prototype read at commit `8c32a9dc`. Sections 2 to 8: PAR-003, PAR-004, PAR-009, PAR-012, PAR-013 and PAR-014. |
| SRC-010 | The Hype Kevin, [You can only keep track of a few agents at once](https://www.tiktok.com/@thehypekevin/video/7704338800524135698) | 4 November 2026 | Transcript supplied by the owner. A secondary review of SRC-009 with its own Claude Code trial. Where the two differ, SRC-009's words win. PAR-003, PAR-009 and PAR-013. |
| SRC-011 | The Hype Kevin, [It's three forty on a Tuesday, and Sam's Claude Code session just hit its limit](https://www.tiktok.com/@thehypekevin/video/7699538524307049729) | 22 October 2026 | Transcript supplied by the owner, read with its on-screen text. A test-app rebuild of one made-up day; every number is the creator's, with Claude Code and Codex versions shown on screen. It also relays posts and a Cloudflare chart that were not checked against their originals. PAR-015 and PAR-011. |
| SRC-012 | The Hype Kevin, [Which skills still help?](https://www.tiktok.com/@thehypekevin/video/7712711486535191826) | 27 November 2026 | Transcript supplied by the owner, read with its on-screen text. Relays Uber's with/without test of its skills and claims from Anthropic and Google staff and a Vercel result, none checked against its original. EXE-003 and VER-007; the A/A noise floor and the rules for our own instructions. |
| SRC-013 | Matt Pocock, [skills](https://github.com/mattpocock/skills) | 4 December 2026 | Primary source, read at commit `e4d08bbd`. Methods adapted into skills, listed under [outside resources](#outside-resources); no principle added. Unverified until measured under the [#1156](https://github.com/Langspan/LangSpan.dev/issues/1156) protocol: with and without, above an A/A noise floor. |
| SRC-014 | Leonardo Maldonado, [rust-skills](https://github.com/leonardomso/rust-skills) | 4 December 2026 | Primary source, read at commit `0e94a9e5`. Two rules adapted into `rust-engineering`: cancel safety of `tokio::select!` branches and struct drop order. Unverified until measured under the [#1156](https://github.com/Langspan/LangSpan.dev/issues/1156) protocol: with and without, above an A/A noise floor. |
| SRC-015 | Morgan Linton, [BeautifulRust](https://github.com/morganlinton/BeautifulRust) | 4 December 2026 | Primary source, read at commit `b9718436`. One idea adapted into `behavioral-equivalence`: keep a port proportionate. Its benchmark ran one arm of each comparison with no noise floor, so its figures aren't used. Unverified until measured under the [#1156](https://github.com/Langspan/LangSpan.dev/issues/1156) protocol: with and without, above an A/A noise floor. |
| SRC-016 | e2e-inc, [e2e](https://github.com/e2e-inc/e2e/tree/bb634c1b) | 4 December 2026 | Primary source, read at commit `bb634c1b`. Its skill test (`packages/e2e/tests/unit/skill.test.ts`) and its `verify` skill's recording advice, listed under [outside resources](#outside-resources); no principle added. |
| SRC-017 | Lauren Tan, [All Code Is Slop (Except Mine)](https://www.youtube.com/watch?v=O_zcc6Xl12g), a talk | Supplied 4 December 2026 | Supplied by the owner with a machine-translated transcript and the owner's summary; in the transcript, "withdrawal requests" means pull requests and "proxies" or "symbols" means agents or tokens. The same author's material appears in SRC-002 and SRC-003. The owner adopted all of its recommendations on 4 December 2026 and called it the most important source in this knowledge system: EXE-012 and the [order of trust](../engineering-standard.md#every-failure-leaves-a-permanent-defense), ORG-001 to ORG-016 under [organic engineering](../engineering-standard.md#organic-engineering), and her comment policy in [ADR 0064](../adr/0064-block-code-comments-in-favor-of-checks.md). It also supports VER-005, DES-016, REV-005 and EXE-009, which already said the same thing. Her order of agent trust has two mandatory base layers, the codebase itself (API design, architecture, folder structure) and static checks (lint rules, type systems, tests), then runtime and formal verification, which also checks that the agent understood the intent, then explanatory text (rules, skills, `AGENTS.md`) for what needs human judgment. Her examples: a misused React API blocked in product code and allowed only inside framework code; imports between two process folders blocked by lint and a dependency checker; lint errors that tell the agent to fix the root cause; timers as workarounds for architectural conflicts; TLA+ for notification flows across devices; Lean for a virtualization library; property-based UI tests; a feature map and custom command-line tools reused in verification skills; a skill for reviewing user-facing state machines beside videos and screenshots; review reduced to verification artifacts; most daily tokens spent on verification; foundation before automation; and an automated project that uses each release as a user and opens a pull request for each bug it finds. Her team blocks about 99% of comments, and LangSpan now does the same. |
| REPO-001 | [Pull request #1099](https://github.com/Langspan/LangSpan.dev/pull/1099), the engineering standard and engineering practice | 3 December 2026 | Merged. The twelve named principles, the review practices, the terminal standards and EXE-011. |
| REPO-002 | Pull requests [#1077](https://github.com/Langspan/LangSpan.dev/pull/1077), [#1081](https://github.com/Langspan/LangSpan.dev/pull/1081) and [#1090](https://github.com/Langspan/LangSpan.dev/pull/1090) | 3 December 2026 | Merged. Live, setup and review. |
| REPO-003 | Website [pull request #63](https://github.com/Langspan/langspan.github.io/pull/63) | 3 December 2026 | Closed in favor of #64. The terminal recordings. |
| REPO-004 | Website repository, [`docs/motion-playbook.md`](https://github.com/Langspan/langspan.github.io/blob/7b80388983c38a753f5f06a9e7777ea7391865b2/docs/motion-playbook.md), its `langspan-motion` skill and its review workflows | 4 December 2026 | First party, read at commit `7b803889`. The brief in numbers, the clock and `renderAt(t)`, motion QA, phone framing and media delivery, adapted into `web-design-engineering`'s [motion reference](../../.agents/skills/web-design-engineering/references/motion.md), and frames drawn from elapsed time in `terminal-design`. Its video encoding, prompt-style and agent-team advice, and the third-party Hallmark and Taste Skill linters its workflows run as report-only, aren't used. No principle added. Unverified until measured under the [#1156](https://github.com/Langspan/LangSpan.dev/issues/1156) protocol. |

[Cursor's `reframe` skill](https://github.com/cursor/plugins/blob/main/pstack/skills/reframe/SKILL.md)
is a way to find the expert terms for a vague problem. SRC-003 mentions it;
it isn't the source of the twelve definitions.

## The knowledge system draft

The owner's "LangSpan Engineering Knowledge System", working draft v0.2 of
3 December 2026, collected the sources above into a constitution, a
principle catalog, thirteen playbooks, a tool index, competency evaluations
and a handoff plan. This repository carries it as follows:

- The constitution is the [priorities and loop](catalog.md#priorities).
- The principles are in the [engineering standard](../engineering-standard.md)
  and [engineering practice](../engineering.md), indexed by ID in the catalog.
- The playbooks are the skills in `.agents/skills/`, one per playbook, plus
  `test-integrity` for the verification principles.
- The tool index is in each skill's tools and method.
- The competency evaluations are the [skill benchmark](../../benchmarks/skills/README.md).
- The draft's own text stays with the owner; this repository doesn't keep a
  second copy.

## Where the IDs come from

The condensed draft in the owner's downloads defines UX, SYS, VER and EXE.
The DES, REV, TUI, STO and PAR IDs come from the living knowledge-system page
and its sources above; the condensed file names them but doesn't define them.

## Reported figures

These figures come from the sources and illustrate a principle. They are
unverified, their units differ, and none is a LangSpan measurement.

- SRC-004, Bun's ahead-of-time compiler. The work reportedly kept Claude Code
  in JavaScript so that the existing tests ran unchanged. Its three-way
  comparison (the existing JIT, the new compiler, and the new compiler with
  types stripped) reported same, refused and different results:
  - test262: 49,473, 1,685 and 0;
  - WebKit: 8,624, 508 and 8;
  - Node.js: 2,894, 81 and 0;
  - Bun: 1,867, 15 and 3;
  - in total about 65,000 runs: 62,858 the same, 2,289 refused and 11
    different.

  Refused cases are not passes. It also reports:
  - 49 million generated programs in five days;
  - 12 of 31 known defects found with a bundled test runner, against 27 of 31
    run one at a time;
  - five compiler attempts, four of them rejected.
- SRC-004, Bun's compiler attempts: about 1 GB of output, an unsound
  naming shortcut, an attempt with about 140 agents, and a compile time cut
  from about 50 seconds to under 20, with about 4× less memory and 2× faster
  startup, compared hourly against the reference.
- SRC-004, Ethan Leonard reportedly went from 15 to 160 pull requests a day,
  after which CI became the bottleneck.
- SRC-004, a Python-to-Rust port, as reported. Over 100 checks were weakened.
  About 98% of the Rust tests passed, while only about a quarter of real
  requests matched.
- SRC-005, as reported in the original article:
  - about 59% of the flagged code was already present at the first review pass;
  - one-round pass rates rose from 65% to 78%;
  - mean rounds fell from 2.08 to 1.32.
- SRC-008, as reported:
  - an approximately 1,000-agent formalization of Fermat's Last Theorem in
    Lean finished in 29 hours;
  - a 20-agent flat-lock experiment delivered the throughput of two or three
    agents;
  - a Claude Code issue described 708 agents, 68 million tokens and no final
    report;
  - one benchmark showed four agents taking about half the elapsed time of
    one, for about twice the compute.

- SRC-009, section 7, as reported. The authors call these results
  indicative only: synthetic workloads, a tool that only consumes time in
  place of coding, and five runs per design, so they measure scheduling, not
  coding.
  - With "Use a subagent for a piece of work when appropriate", the single
    session called no subagent in any of 5 runs.
  - With the delegation-first prompt ("Every message of the chat reaches you,
    so work you run yourself keeps stopping for new messages. Prefer handing
    each piece of work to a subagent of its own, and do only small things
    yourself"), it delegated in 4 of 5 runs. In the fifth it judged the work
    "small" and did it itself.
  - Task completion time, p50/p95 minutes: Super-agent 12.4/15.7, without
    pass-through 12.6/15.5, neutral prompt 20.4/29.5, delegation prompt
    13.8/29.0.
  - Cache-read tokens per run, all sessions: 23.2M, 31.8M, 6.1M and 10.8M in
    the same order. The two-level design traded tokens for shorter, more
    stable completion times.
  - Router batching: from about 1 to about 40 decisions a minute, the average
    batch grew from 1.0 to 2.8 and the amortized time per decision fell from
    6.4 s to 1.6 s.
- SRC-009, section 4.2: a cap of 100 words per instant-message reply is a
  rule the authors say they verified. It applies to replies to people; the
  full background and verification results go on the pull request.
- SRC-010, the reviewer's own trial, as reported: five SymPy bugs and fifteen
  other messages over twenty minutes in Claude Code, one run per design, graded
  by the maintainers' tests. The lead handed off 0, 4 and 5 of 5 tasks with
  the stock prompt, the delegation sentence and a lead without work tools.
  The stock lead reported all five fixed; none of the five test groups fully
  passed, and the lead without work tools fully passed one. The reviewer
  says one run ranks nothing and some tests check more than was asked.
- SRC-010 reports that in that run the lead without work tools still waited
  on foreground workers. Told to delegate in the background, a lead answered
  in about 1.2 to 1.6 seconds with its workers running, in three runs on a
  small test repository with Claude Code 2.1.314.
- SRC-011, as reported, from the creator's test app (one run of a made-up
  day, not a rate): turns matched about 96% from cache. After a model switch
  the next turn read 0% from cache in Claude Code and Codex, cost 9.5 times
  the turn before in Codex, and about 5 times in Claude Code when switching to
  a model half the price; switching back recovered 79% (Claude Code) and 67%
  (Codex). After `/compact`, 41% was read from cache (97% before) and the
  turn cost about 9 times the one before. Rewriting a line of the
  instructions every turn left the cache at 96.8%. A seventy-five-minute
  lunch outlasted a one-hour lifetime.
- SRC-011, relayed claims, not verified here: Claude Code asks for a
  one-hour lifetime for the main conversation on subscriptions and five
  minutes for subagents; a large idle conversation is compacted before the
  hour ends; Codex keeps the cache indefinitely for logged-in users, per a
  Codex team member's post; a one-hour cache write costs twice a five-minute
  one, and a Claude Code team member wrote that giving subagents one hour
  saves "nowhere near 12x". The price key shows input 1x, cache read 1/20 and
  cache write 1.25x.
- SRC-011, Cloudflare's AI code reviewer, as charted: first-request cache hits
  rose from 14.0% to 90.7% (coordinator), 23.4% to 99.1% (compliance), 25.9%
  to 99.5% (code quality), 17.7% to 98.3% (security) and 20.2% to 98.8%
  (performance), over 14,806 to 23,648 new sessions per agent, after moving
  changing lines behind the shared instructions. With other fixes a review
  went from $2.43 to $0.77.
- SRC-012, Uber's skill test, as reported: more than 5,300 skills, over a
  million runs in a month; eleven kinds of skill run with and without, a judge
  blind to the arm picking the better answer, and identical pairs run to
  find the noise. Seven kinds won above the noise, with document download
  picked 91% of the time; four landed inside it, including code search at 49%
  and tool discovery at 48%. With the warehouse skill off, tool calls rose
  by 13%, the error rate of those calls rose sixfold and time rose 31%. Moving repeated steps
  into a script made one search skill 32% cheaper; handing a trace reader's
  output to a cheaper subagent made it 46% cheaper.
- SRC-012, relayed claims, not verified here: Anthropic cut over 80% of
  Claude Code's system prompt for its newest models with no measurable loss
  on its coding evaluations; a Claude Code team member says `NEVER` and
  `IMPORTANT` lines now add tool calls and worsen results; one author's small
  test of 20 runs on one model cost $2.77 with a three-line `CLAUDE.md`
  (19 passed), $4.60 with a file of about 1,500 words (18) and $6.28 with a
  legacy file and skills (19); a Vercel test reported that an agent never
  used a Next.js skill in 56% of runs while a docs index in `AGENTS.md`
  passed every test. The video says its author's test is small and the
  setups differ.
- SRC-017, as Lauren Tan reports them in the talk: 3,000 pull requests a
  month by her and 11,000 by the team, 227 contributors in October, about
  0.5% of pull requests reverted, a stable release every day, a faster app
  and about 99% of comments blocked. She and an engineer she cites spend
  about 70% of their daily tokens on verification.

## Outside resources

Each resource was read in its actual files, with its license checked, on
3 December 2026.

| Resource | License | Verdict | What LangSpan takes |
| --- | --- | --- | --- |
| [Agent Skills specification](https://agentskills.io/specification) | Open specification | Adopt | Skill layout and frontmatter rules, checked by `scripts/knowledge-check.py`. |
| [OpenAI, harness engineering](https://openai.com/index/harness-engineering/) | Article | Reference | `AGENTS.md` as a map, docs as the system of record, mechanical checks with actionable messages. |
| [anthropics/skills, skill-creator](https://github.com/anthropics/skills/tree/main/skills/skill-creator) | Apache-2.0 | Adapt | The trigger evaluation (should-trigger and near-miss queries, repeated runs, a held-out set) and with- and without-skill comparison, reimplemented in `benchmarks/skills/`. |
| [openai/skills](https://github.com/openai/skills) | Mostly Apache-2.0; deprecated | Reference | The pattern of a skill with a deterministic script and a `--json` flag. |
| [cursor/plugins, pstack](https://github.com/cursor/plugins/tree/main/pstack) | MIT, per plugin | Adapt | The benchmark checklist, the proof ladder for a safety claim, a check shown failing before it is trusted, and the keep-or-revert loop. |
| [emilkowalski/skills](https://github.com/emilkowalski/skills) | MIT | Adapt | The frequency model, curve, durations and scales for the website, and worst-case data for the terminal interface. |
| [obra/superpowers](https://github.com/obra/superpowers) | MIT | Adapt | The evidence gate before claiming completion, root cause before a fix, and the skill size limit. Its hook that injects a skill into every session is rejected as too invasive. |
| [EveryInc/compound-engineering-plugin](https://github.com/EveryInc/compound-engineering-plugin) | MIT | Adapt | Reviewers chosen by what the diff touches, anchored confidence and quote-the-line findings. Its cross-provider review, which sends code to other services, is rejected. |
| [trailofbits/skills](https://github.com/trailofbits/skills) | CC-BY-SA-4.0 | Adapt the method only | The property strength ladder and the equivalent-mutant triage, rewritten in LangSpan's words; the share-alike text isn't copied into Apache-2.0 files. |
| [karpathy/autoresearch](https://github.com/karpathy/autoresearch) | No license file | Reference | The fixed-budget keep-or-revert experiment loop; no text copied. |
| [deepseek-ai/dsh-superagent-prototype](https://github.com/deepseek-ai/dsh-superagent-prototype) | MIT | Reference | The orchestrator and worker prompts, background shell jobs after 5 seconds, and reports that arrive as messages instead of waits. Its workers run commands without approval as the operator's OS user, which LangSpan rejects; no code copied. |
| [Claude Code subagents](https://code.claude.com/docs/en/sub-agents) | Product documentation | Adopt | The `tools`, `disallowedTools` and `background` fields and the `Agent(worker)` allowlist used by `.claude/agents/`, checked 3 December 2026. |
| [mattpocock/skills](https://github.com/mattpocock/skills/tree/e4d08bbd9e963d9c2ffabefe892a6b2e7f3d1ed1) (SRC-013) | MIT; notice [below](#mit-notice-for-mattpocockskills) | Adapt | From `diagnosing-bugs`, the `defect-diagnosis` skill: a fast failing check before any hypothesis, a shrunk case, three to five refutable hypotheses, tagged temporary logs and a missing test level as a finding. From `to-tickets`, expand–contract sequencing for a codebase-wide refactor, in `backlog-refinement`. From `code-review`, spec and standards findings reported as separate lists, in `engineering-review`. From `writing-for-agents`, one trigger for each case in a description and the wanted behavior instead of a ban, in [maintaining the knowledge](maintaining.md#how-hosts-find-the-skills). From `grilling`, facts looked up and only decisions put to the owner, one round at a time with a recommended answer, in `product-discovery`. Its human-in-the-loop script and the `pr` skill aren't used. Unverified until measured, as SRC-013 says. |
| [leonardomso/rust-skills](https://github.com/leonardomso/rust-skills/tree/0e94a9e517cb2539bfd30694f5d785f610c27374) (SRC-014) | MIT, Copyright (c) 2025 Leonardo Maldonado | Adapt | From `async-cancel-safety` and `mem-drop-order`, one line each in `rust-engineering`, in our words. Most of the rest is skipped: clippy, with `unwrap`, `expect` and `panic` denied in `scripts/check.sh`, `unsafe_code` forbidden and `await_holding_lock`, already covers it, or it is generic Rust. Unverified until measured, as SRC-014 says. |
| [morganlinton/BeautifulRust](https://github.com/morganlinton/BeautifulRust/tree/b9718436d77ee7bcf17cdcb6aa27628feb95d97a) (SRC-015) | MIT, Copyright (c) 2026 Morgan Linton; its `references/effective-rust.md` is CC BY-NC-ND and wasn't used | Adapt | From its rust-port guidance, section 4: keep a port proportionate, in `behavioral-equivalence`. Most of the rest is skipped as covered by clippy or generic Rust. Its benchmark ran one arm each with no noise floor. Unverified until measured, as SRC-015 says. |
| [e2e-inc/e2e](https://github.com/e2e-inc/e2e/tree/bb634c1b) (SRC-016) | Apache-2.0 | Adapt | From its skill test, a description that a YAML parser reads as written, with no ": ", checked by `scripts/knowledge-check.py`; the check is our own Python, no code copied. From its `verify` skill, two lines in `terminal-design`: wait for specific screen text before capturing a recording, and watch a recording before attaching it. |

### MIT notice for mattpocock/skills

The files that adapt SRC-013 carry its text under this notice:

- `.agents/skills/defect-diagnosis/SKILL.md`
- `.agents/skills/backlog-refinement/SKILL.md`
- `.agents/skills/engineering-review/SKILL.md`
- `.agents/skills/product-discovery/SKILL.md`
- `.agents/skills/test-integrity/references/guidance-ablation.md`
- `docs/engineering/maintaining.md`

```text
MIT License

Copyright (c) 2026 Matt Pocock

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Domain engineering resources

The [domain intake](domain-intake.md) ties these sources to observable LangSpan decisions. The [Rust source audit](../../.agents/skills/rust-engineering/references/sources.md) records the inspected revisions, licenses, executable surfaces and decisions for Apollo GraphQL Skills, Actionbook Rust Skills and Microsoft Pragmatic Rust Guidelines. The [architecture source audit](../../.agents/skills/software-architecture/references/sources.md) covers Matt Pocock's skills, eralmansouri's collection, rust-analyzer and Ousterhout. No third-party plugin was installed.

| Supporting reference | Provenance and terms inspected | Decision |
| --- | --- | --- |
| [Rust API Guidelines](https://github.com/rust-lang/api-guidelines) | Rust project, MIT or Apache-2.0. Naming, type safety and future-proofing chapters. | Reference when a new type or conversion changes a public boundary. |
| [Tokio shutdown](https://tokio.rs/tokio/topics/shutdown) | Tokio project website, MIT. The guide separates shutdown signal, propagation and waiting. | Reference. Inspect the locked task API before relying on cancellation. |
| [SQLite WAL](https://sqlite.org/wal.html) and [query plans](https://sqlite.org/eqp.html) | SQLite project documentation. The project dedicates SQLite source to the public domain. Reference links only. | Reference reader and writer interaction, checkpointing and index selection. |
| [RustSec advisory database](https://github.com/rustsec/advisory-db/blob/main/LICENSE.txt) | RustSec database under CC0 with explicitly attributed CC-BY-4.0 GHSA entries. | Reference through the existing audit and deny checks. |
| [Ratatui raw mode](https://ratatui.rs/concepts/backends/raw-mode/) | Ratatui project's MIT-licensed website. Consult the backend's version-specific API for actual cleanup. | Reference for terminal ownership with a real disconnect or interrupted setup. |

These supporting materials were read as documentation. The [workspace examples](../../.agents/skills/rust-engineering/references/boundaries.md) link the locked Tokio, rusqlite, Serde, rmcp, Ratatui and Crossterm APIs. Their existing runtime features and permissions remain governed by the workspace manifest, lockfile and dependency policy.
## Internal product workflows

The [factory source decisions](../factory/sources.md) record reviewed revisions, rights, execution permissions and adoption decisions. The [website inventory](../factory/release-to-market.md) identifies its canonical production components and advisory resources.
