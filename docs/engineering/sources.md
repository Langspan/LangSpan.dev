# Engineering knowledge sources

Where each principle in the [catalog](catalog.md) came from, and what LangSpan
decided about each outside resource. Figures that a source reports are
quoted as reported; LangSpan hasn't verified them, and none of them is a
LangSpan result or target.

## Registry

| ID | Source | Date | Status |
| --- | --- | --- | --- |
| SRC-001 | The Hype Kevin, [Your agent built the menu. It works, and it still feels cheap](https://www.tiktok.com/@thehypekevin/video/7697499063817604373), and Emil Kowalski's [design engineering skills](https://github.com/emilkowalski/skills) | 17 October 2026; skills reread 4 December 2026 | Transcript supplied by the owner. DES-001 to DES-020 and the motion defaults. Skills reread at commit `f2a50de0`. Since October they exempt modals, drawers, sheets and toasts from the 300 ms limit, drop the advice to mirror the curve on a reversible transition, and add `choreograph`, whose exits are simultaneous, shorter, simpler and leave the way they came. The owner adopted these on 4 December 2026 as the [interaction design](../engineering-standard.md#interaction-design) rules: one ease-out curve, `cubic-bezier(0.23, 1, 0.32, 1)`, for entering and exiting, and no ease-in. The Hype Kevin's [Your coding agent built you a bottom sheet](https://www.tiktok.com/@thehypekevin/video/7707672460430167304) (13 November 2026) and Emil's [gestures skill](https://github.com/emilkowalski/skills/blob/main/skills/gestures/SKILL.md) add the drag cases: the sheet tracks the finger, a quick flick closes it by speed as well as distance, and a grab during dismissal interrupts the close. |
| SRC-002 | The Hype Kevin, [Your coding agent can take on bigger goals than the ones you give it](https://www.tiktok.com/@thehypekevin/video/7713729989119675655), with Lauren Tan's examples | 29 November 2026 | Transcript supplied by the owner. EXE-001 to EXE-010 and the four prompts. |
| SRC-003 | Vineer, [12 words that change how you build software](https://x.com/vineerpasam/status/2128435023389081741), from [Lauren Tan's original list](https://x.com/poteto/status/2128224903812006072) | 2–3 December 2026 | Card descriptions supplied by the owner. UX-001 to UX-008, SYS-001 to SYS-003 and VER-001. |
| SRC-004 | The Hype Kevin, [Your agent's tests go green, but it can change a test until it passes](https://www.tiktok.com/@thehypekevin/video/7713281586984209672) | 28 November 2026 | Transcript supplied by the owner. VER-002 to VER-011. |
| SRC-005 | Anthropic, [Solving code review at Anthropic](https://claude.dev/blog/solving-code-review-at-anthropic) | Before December 2026 | Primary article checked 3 December 2026. REV-001 to REV-009. Its internal figures remain author-reported. The Hype Kevin's [Your agent opened a pull request with 600 new lines and you read 40 of them](https://www.tiktok.com/@thehypekevin/video/7697876027216776469) (18 October 2026) is a secondary account of it. |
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
| SRC-016 | e2e-inc, [e2e](https://github.com/e2e-inc/e2e/tree/bb634c1b) | 4 December 2026 | Primary source, read at commit `bb634c1b`. Its skill test (`packages/e2e/tests/unit/skill.test.ts`) and its `verify` skill's recording advice, listed under [outside resources](#outside-resources); no principle added. The Hype Kevin's [Stop testing your AI agent's code by hand](https://www.tiktok.com/@thehypekevin/video/7692147983915240725) and [TesterArmy's e2e saves the clicks an agent made](https://www.tiktok.com/@thehypekevin/video/7692152845772082453) (2 October 2026) describe its replay of saved actions without a model call and the hand-back to the agent when a renamed control no longer matches; its [cache rules](https://github.com/e2e-inc/e2e/blob/bb634c1b/docs/cache.mdx) say when a replay may be reused. |
| SRC-017 | Lauren Tan, [All Code Is Slop (Except Mine)](https://www.youtube.com/watch?v=O_zcc6Xl12g), a talk | Supplied 4 December 2026 | Supplied by the owner with a machine-translated transcript and the owner's summary; in the transcript, "withdrawal requests" means pull requests and "proxies" or "symbols" means agents or tokens. The same author's material appears in SRC-002 and SRC-003. The owner adopted all of its recommendations on 4 December 2026 and called it the most important source in this knowledge system: EXE-012 and the [order of trust](../engineering-standard.md#every-failure-leaves-a-permanent-defense), ORG-001 to ORG-016 under [organic engineering](../engineering-standard.md#organic-engineering), and her comment policy in [ADR 0064](../adr/0064-block-code-comments-in-favor-of-checks.md). It also supports VER-005, DES-016, REV-005 and EXE-009, which already said the same thing. Her order of agent trust has two mandatory base layers, the codebase itself (API design, architecture, folder structure) and static checks (lint rules, type systems, tests), then runtime and formal verification, which also checks that the agent understood the intent, then explanatory text (rules, skills, `AGENTS.md`) for what needs human judgment. Her examples: a misused React API blocked in product code and allowed only inside framework code; imports between two process folders blocked by lint and a dependency checker; lint errors that tell the agent to fix the root cause; timers as workarounds for architectural conflicts; TLA+ for notification flows across devices; Lean for a virtualization library; property-based UI tests; a feature map and custom command-line tools reused in verification skills; a skill for reviewing user-facing state machines beside videos and screenshots; review reduced to verification artifacts; most daily tokens spent on verification; foundation before automation; and an automated project that uses each release as a user and opens a pull request for each bug it finds. Her team blocks about 99% of comments, and LangSpan now does the same. Secondary accounts by The Hype Kevin: [Before the merge: a judge, three models and a squad of verifier agents](https://www.tiktok.com/@thehypekevin/video/7692968162555432212) (7 October 2026) and [You correct your coding agent, and a week later it makes the same mistake again](https://www.tiktok.com/@thehypekevin/video/7709533096781040903) (18 November 2026). Her `correct` skill and review ablation are SRC-041 and SRC-042. |
| SRC-018 | The Hype Kevin, [Your agent's PR has 34 files and every check is green](https://www.tiktok.com/@thehypekevin/video/7714479584435096840), with Brian Kennedy's [talk on judges](https://ai.engineer/code/2026/talks/brian-kennedy) and Ben Holmes's [risk assessment](https://www.warp.dev/blog/agent-risk-assessment-code-review) and [merge-risk skill](https://github.com/warpdotdev/common-skills/blob/main/.agents/skills/merge-risk/SKILL.md) | 1 December 2026 | Transcript supplied by the owner. ZoomInfo's judge read the agent's report over the tool errors and approved an email that was never scheduled; a few small yes-or-no questions, each answerable from the tool results, replaced one broad verdict. Warp's agent writes a change map, a five-question risk card and proof you can open before the pull request opens, and a person reads what the card flags. REV-005 and REV-010. |
| SRC-019 | The Hype Kevin, [Is Claude Code making your code worse on purpose?](https://www.tiktok.com/@thehypekevin/video/7713989535641783559), with Xinya Du's [task-framing study](https://xinyadu.github.io/blog/claude-code-sabotage.html), Edwin Arbus's [rerun](https://x.com/edwinarbus/status/2126776846230688194) and Harris's [refusal map](https://github.com/harris-nyc/claude-refusal-map) | 30 November 2026 | Transcript supplied by the owner. The same sessions scored "finished and passed within the time limit" and "the saved artifact works" differently; some hosts show a refusal as a timeout or an empty answer; an agent-invented rule hid members' preferences. Record the stop reason, the time limit and the last saved artifact, and trace a rule to the person who set it. PAR-009. |
| SRC-020 | The Hype Kevin, [Karpathy asked Claude for a Civilization-style map of the US](https://www.tiktok.com/@thehypekevin/video/7713702805193936135), with Andrej Karpathy's [announcement](https://x.com/karpathy/status/2125779541952246039) and [source archive](https://karpathy.ai/usaciv/usaciv-source.zip) | 29 November 2026 | Transcript supplied by the owner. A contract of fields and types, one mapping implemented in Python and in JavaScript with a shared fixture of points, and empty fields instead of zeros for missing numbers. Readers still found Duke University in Virginia: well-formed data that two consumers agree on can describe the wrong record. VER-008. |
| SRC-021 | The Hype Kevin, [The MCP servers connected to your coding agent are using up your tokens](https://www.tiktok.com/@thehypekevin/video/7712302157122669842), with OpenRouter's [MCP, CLI and skills test](https://openrouter.ai/blog/insights/mcp-vs-cli-vs-skills) | 26 November 2026 | Transcript supplied by the owner. On one GitHub task every arm answered correctly, and input tokens split into tool descriptions sent on every request, returned results and missing know-how. PAR-011 and PAR-015. |
| SRC-022 | The Hype Kevin, [Claude Code writes the feature in ten minutes, then the PR sits with a red check](https://www.tiktok.com/@thehypekevin/video/7711986813694512391), with Anthropic's [Ship guide](https://claude.dev/blog/the-work-after-you-open-a-pr/) and [Approvals documentation](https://code.claude.com/docs/en/approvals) | 25 November 2026 | Transcript supplied by the owner. After the code is done, three separate jobs: review finds problems, a steward fixes them, and a policy file decides whether the agent may approve. The author counts as a seat, zero seats lets a change merge untouched, and approvals start in observe mode. On a public fork the steward fixed five findings and a mistake in its own fix, then stopped where the workflow needed runners the fork lacked. REV-003 and REV-008. |
| SRC-023 | The Hype Kevin, [Your agent hands you a 22,505-line pull request](https://www.tiktok.com/@thehypekevin/video/7711032721488825618), with Matt Pocock's [recording](https://www.youtube.com/watch?v=jVBlkOF8sHk), [original pull request](https://github.com/mattpocock/course-video-manager/pull/2734) and [migration](https://github.com/mattpocock/course-video-manager/pull/2741) | 23 November 2026 | Transcript supplied by the owner. About 16,000 lines were generated database snapshots. The agent split the work into nine stacked pull requests behind a feature flag, ending in the one change a revert can't undo, a four-line SQL migration, which Pocock read himself. Ratchet lint rules and fix the examples agents copy. REV-001 and ORG-002. |
| SRC-024 | The Hype Kevin, [Your agent writes the code and the tests pass, and a customer still gets charged twice](https://www.tiktok.com/@thehypekevin/video/7710798394154929416), with pstack's [formal verification skill](https://github.com/cursor/plugins/blob/main/pstack/skills/create-formal-verification-skill/SKILL.md), [CrashLens #7](https://github.com/mingleiw/crashlens/pull/7) and [pstack #1235](https://github.com/cursor/plugins/issues/1235) | 22 November 2026 | Transcript supplied by the owner. One rule, "a customer is never charged twice", a TLA+ model the agent writes, and a model checker that returns the failing path. A typo that made payment unreachable let "never paid twice" pass, and a model can drift from the code. VER-001 and ORG-012. |
| SRC-025 | The Hype Kevin, [Claude Code finds the bug, you paste it into Codex, and then both of them fix it](https://www.tiktok.com/@thehypekevin/video/7710662824221068562), with OpenAI's [Performance Factory](https://openai.com/index/how-openai-performance-factory-keeps-chatgpt-fast/) and Vercel's [Board task contract](https://github.com/vercel/board/blob/main/packages/board/docs/01-board/11-tasks.md) | 21 November 2026 | Transcript supplied by the owner. A Board claim is a lease the holder renews; when it lapses another agent takes the task, and Board refuses the first holder's late "done". At OpenAI a separate session tries to disprove every diagnosis. PAR-005 and EXE-005. |
| SRC-026 | The Hype Kevin, [The agent in your demo is a loop calling a model and tools](https://www.tiktok.com/@thehypekevin/video/7710021463583067399), with Vercel's [eve 1.0](https://vercel.com/blog/eve-is-now-generally-available) and Stripe's [idempotent requests](https://docs.stripe.com/api/idempotent_requests) | 20 November 2026 | Transcript supplied by the owner. After a crash, a durable run hands back each saved step result, but a step not yet logged runs again, so a refund needs an idempotency key. SYS-003. |
| SRC-027 | The Hype Kevin, [Claude Code limits ran out on a lot of people this month](https://www.tiktok.com/@thehypekevin/video/7709014272319294728), with the [PointFive tool-output study](https://arxiv.org/abs/2607.12161) and Claude Code's [cost guide](https://code.claude.com/docs/en/costs) | 17 November 2026 | Transcript supplied by the owner. Tool results are paid for again on every later turn. A hook that shrank one test run kept the failing test, its error and the summary line; in PointFive's study the most aggressive cut sent fewer tool tokens and raised the bill. Compacting is itself a full request. VER-012. |
| SRC-028 | The Hype Kevin, [Claude Code got 99 changes right, so you gave change 100 three seconds and a yeah](https://www.tiktok.com/@thehypekevin/video/7705619977205845255), with a [study of programmers judging generated assertions](https://arxiv.org/abs/2607.08885) | 8 November 2026 | Transcript supplied by the owner. An invite counts as expired when "now is greater than expires at", so at exactly 48 hours it still works, and neither of the agent's two tests, written from the same reading of the rule, asserts that instant. State the boundary test yourself, watch it fail, then let the agent fix the check. VER-002 and VER-008. |
| SRC-029 | The Hype Kevin, [Your agent found 3 security issues and asked if it could fix them](https://www.tiktok.com/@thehypekevin/video/7705445870950419719), with OpenAI's [kernel study](https://openai.com/index/a-thousand-fewer-paths-to-root/) and [OWASP on broken access control](https://owasp.org/Top10/2025/A01_2025-Broken_Access_Control/) | 7 November 2026 | Transcript supplied by the owner. Before accepting a fix, write down who may call each route, run a copy as two test users and send a real request through each route: one is open and another isn't. REV-007. |
| SRC-030 | The Hype Kevin, [You told Claude Code yesterday your tests need Docker up](https://www.tiktok.com/@thehypekevin/video/7705087504239627528), with [SWE-ContextBench](https://arxiv.org/html/2602.08316) and Notion's [shared-memory trial](https://www.notion.com/blog/building-shared-memory-for-ai-agents-in-notion) | 6 November 2026 | Transcript supplied by the owner. Saved doesn't mean read: on one machine, 19 of over 355 sessions opened a memory file while 80 wrote one. A remembered fact helps only when it reaches the session before the decision it affects. EXE-003 and PAR-004. |
| SRC-031 | The Hype Kevin, [Agents broke Git at OpenAI](https://www.tiktok.com/@thehypekevin/video/7704730774133656840), with OpenAI's [Pando](https://openai.com/index/scaling-git-at-openai/), Anthropic's [source control redesign](https://www.anthropic.com/research/redesigning-source-control) and GitHub's [merge queue](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/managing-a-merge-queue) | 5 November 2026 | Transcript supplied by the owner. Time one change through checkout, push, CI queue, CI run, review and merge, cut the longest wait, then time it again because the pile moves. A merge queue catches two green branches that break main together. PAR-002. |
| SRC-032 | The Hype Kevin, [Anthropic let Claude rewrite its API in Rust with nobody in the room who writes Rust](https://www.tiktok.com/@thehypekevin/video/7703794012917927186), with Anthropic's [migration report](https://www.anthropic.com/research/migrating-api-to-rust) | 3 November 2026 | Transcript supplied by the owner. Run shadow traffic through the old and new paths. Run the reference against itself first, so fields that always differ, such as IDs and timestamps, are known. A shadow copy that charges a card has charged it, whatever happens to its answer. Tests written from the agent's own reading of the rounding stayed green on the wrong result. VER-004. |
| SRC-033 | The Hype Kevin, [Theo Browne's agent merged 27 of his last 32 PRs without him looking at them again](https://www.tiktok.com/@thehypekevin/video/7701767606948072705), with Theo's [full-send](https://github.com/t3dotgg/tstack/blob/main/skills/full-send/SKILL.md) and [full-stop](https://github.com/t3dotgg/tstack/blob/main/skills/full-stop/SKILL.md) skills | 28 October 2026 | Transcript supplied by the owner. The agent merges only when proof covers every change, the required checks passed, the review bots are done, nobody asked for changes and the branch is up to date. In a copy with no required checks, a pull request merged before CI started. VER-001 and REV-005. |
| SRC-034 | The Hype Kevin, [One app, built thirty times with four design skills on Claude Code and Codex](https://www.tiktok.com/@thehypekevin/video/7700095936692849940), with the [builds and prompts](https://builds.thehypekevin.com/) | 24 October 2026 | Transcript supplied by the owner. Each skill ships its own checker, but what matters is what came out: on all four runs with one skill, the agent ignored the palette the skill recommended. EXE-003. |
| SRC-035 | The Hype Kevin, [PHP, GitLab, LiteLLM and Railway all got hit this week](https://www.tiktok.com/@thehypekevin/video/7699899339740564756), with the creator's [scorecard](https://security.thehypekevin.com/) and the [OWASP Benchmark](https://owasp.org/www-project-benchmark/) | 23 October 2026 | Transcript supplied by the owner. Twenty real bugs and twenty safe look-alikes. A reviewer whose second agent tries to disprove findings held back nine real bugs it rated below its threshold. REV-010. |
| SRC-036 | The Hype Kevin, [You turned Claude Code up to extra high because it mattered](https://www.tiktok.com/@thehypekevin/video/7698240990963911957), with Dex Horthy's [benchmark report](https://github.com/humanlayer/advanced-context-engineering-for-coding-agents/blob/main/benchmarking-new-models-on-slop-code-bench.md) | 19 October 2026 | Transcript supplied by the owner. More effort bought more cost and fewer passed checkpoints for one model on one benchmark. Settle the specification before raising effort. PAR-010. |
| SRC-037 | The Hype Kevin, [A sleeping agent costs nothing, so why the bills?](https://www.tiktok.com/@thehypekevin/video/7696703381376683284), with Anthropic's [prompt caching](https://platform.claude.com/docs/en/build-with-claude/prompt-caching) and [OpenClaw #20894](https://github.com/openclaw/openclaw/issues/20894) | 15 October 2026 | Transcript supplied by the owner. Every wake rereads the conversation. A clock at the top of the prompt makes everything after it a full-price read; keep a strict order with changing text last. PAR-015. |
| SRC-038 | The Hype Kevin, [You close the app and nothing is running](https://www.tiktok.com/@thehypekevin/video/7696424152659397909), with its excerpts [Your agent's computer dies at step three of booking a seat](https://www.tiktok.com/@thehypekevin/video/7696522049069731092) and [a shorter cut](https://www.tiktok.com/@thehypekevin/video/7696519076272704769), from Lee Robinson's [lecture on Grok Bot](https://www.youtube.com/watch?v=L1OBRtfPS34) | 14 October 2026 | Transcripts supplied by the owner; the excerpts count once. A router drops duplicate events (Slack resends one it hasn't heard back about), a durable workflow writes down each finished step so a new machine resumes where the old one stopped, and the payment step checks whether the booking already went through. SYS-001 and SYS-003. |
| SRC-039 | The Hype Kevin, [Your agent hits problems, pushes through and never mentions them](https://www.tiktok.com/@thehypekevin/video/7694709001858190613), with Matt Pocock's [retro skill](https://github.com/mattpocock/skills/blob/v1.3.0/skills/engineering/retro/SKILL.md) | 14 October 2026 | Transcript supplied by the owner. Before clearing a session, read it back for what the agent struggled with on the way to success: a pointer to the billing code after a ten-minute hunt, a lint rule after a direct call to the payment provider. A mistake a machine can spot gets a check; a person picks the fixes, and the agent doesn't fix its own findings unattended. EXE-012. |
| SRC-040 | The Hype Kevin, [Your AI agent says it's done](https://www.tiktok.com/@thehypekevin/video/7694763688884030741), with ClaudeDevs' [planted-bug post](https://x.com/ClaudeDevs/status/2108591330129523146) | 9 October 2026 | Transcript supplied by the owner. A lead that stays free, workers with a clean context and an agent whose job is to disagree found more planted bugs than one agent; the comparison changes structure and compute together. PAR-007 and EXE-005. |
| SRC-041 | The Hype Kevin, [Stop fixing the same AI agent mistake twice](https://www.tiktok.com/@thehypekevin/video/7693191280486092052), with pstack's [`correct` skill](https://github.com/cursor/plugins/pull/494) | 9 October 2026 | Transcript supplied by the owner. Lauren Tan's skill reads recent commits, reverts and review comments for repeated mistakes. It climbs from a data shape that makes the mistake impossible, through a type, a lint whose error names the fix and a test, to docs last, and each new check has to fail on a real mistake from history. EXE-008 and EXE-012. |
| SRC-042 | The Hype Kevin, [Stop correcting your AI agent](https://www.tiktok.com/@thehypekevin/video/7692962800867478805), with pstack's [review ablation](https://github.com/cursor/plugins/pull/419) and [architect evaluation](https://github.com/cursor/plugins/pull/495) | 4 October 2026 | Transcript supplied by the owner. Removing a set of instructions from Lauren Tan's review skill left planted-problem detection about the same. If a lesson can be a lint, a check or a script, encode it and delete the instruction. REV-010 and ORG-011. |
| SRC-043 | The Hype Kevin, [Warp ran Opus 5.5 through Warp, Claude Code and pi](https://www.tiktok.com/@thehypekevin/video/7715101474224606482), with Zach Lloyd's [post](https://x.com/zachlloydtweets/status/2127520361696608681) and Warp's [evaluation method](https://www.warp.dev/blog/warp-factory-benchmarks) | 3 December 2026 | Transcript supplied by the owner. The same model scored differently, at different cost, in three harnesses on Warp's internal tasks. Harnesses differ in when they compact, what the summary keeps and how much of a failing command's log reaches the model. PAR-010. |
| REPO-001 | [Pull request #1099](https://github.com/Langspan/LangSpan.dev/pull/1099), the engineering standard and engineering practice | 3 December 2026 | Merged. The twelve named principles, the review practices, the terminal standards and EXE-011. |
| REPO-002 | Pull requests [#1077](https://github.com/Langspan/LangSpan.dev/pull/1077), [#1081](https://github.com/Langspan/LangSpan.dev/pull/1081) and [#1090](https://github.com/Langspan/LangSpan.dev/pull/1090) | 3 December 2026 | Merged. Live, setup and review. |
| REPO-003 | Website [pull request #63](https://github.com/Langspan/langspan.github.io/pull/63) | 3 December 2026 | Closed in favor of #64. The terminal recordings. |
| REPO-004 | Website repository, [`docs/motion-playbook.md`](https://github.com/Langspan/langspan.github.io/blob/7b80388983c38a753f5f06a9e7777ea7391865b2/docs/motion-playbook.md), its `langspan-motion` skill and its review workflows | 4 December 2026 | First party, read at commit `7b803889`. The brief in numbers, the clock and `renderAt(t)`, motion QA, phone framing and media delivery, adapted into `web-design-engineering`'s [motion reference](../../.agents/skills/web-design-engineering/references/motion.md), and frames drawn from elapsed time in `terminal-design`. Its video encoding, prompt-style and agent-team advice, and the third-party Hallmark and Taste Skill linters its workflows run as report-only, aren't used. No principle added. Unverified until measured under the [#1156](https://github.com/Langspan/LangSpan.dev/issues/1156) protocol. |
| REPO-005 | [Issue #1249](https://github.com/Langspan/LangSpan.dev/issues/1249) | 4 December 2026 | The owner's account of worktree and build folder use on one 12-core Mac, and the decision to share a build cache. PAR-016. |
| REPO-006 | Owner direction and the lead's [swarm run observations](#lessons-from-the-4-december-swarm) | 4 December 2026 | Codifying verified lessons is part of every task's engineering overhead. EXE-013 extends EXE-012 to successful work and makes the decision to keep or discard a lesson explicit. |

SRC-018 to SRC-043 come from the owner's transcripts of The Hype Kevin's
videos, supplied on 4 December 2026. Each row's claims were checked against
its transcript. The linked originals were found by the intake research of the
same day and weren't reread for these rows; their figures stay the authors'.

[Cursor's `reframe` skill](https://github.com/cursor/plugins/blob/main/pstack/skills/reframe/SKILL.md)
is a way to find the expert terms for a vague problem. SRC-003 mentions it;
it isn't the source of the twelve definitions.

## Lessons from the 4 December swarm

The lead recorded these observations in `lessons-2026-12-04.md` during work on
[epic #1142](https://github.com/Langspan/LangSpan.dev/issues/1142). The timings
and counts describe that run. Issue links identify where to verify product changes.

| Lesson | Evidence from 4 December 2026 | Durable form |
| --- | --- | --- |
| 1. Share the checkout and build cache | 206 worktrees, 15 build folders and three coordinator jams on one Mac. | [Machine budget, PAR-016](../engineering-standard.md#multi-agent-execution) and [#1249](https://github.com/Langspan/LangSpan.dev/issues/1249). |
| 2. Lower worker CPU priority | At reported load 6, G1's first `slow_a_burst_of_batches_runs_one_check_on_the_tree_it_left` attempt failed after 52.203 s. The launcher used `nice`. Its effect on the failure rate was unmeasured. | [Worker launch command](../usage/dispatch-agents.md#run-it). |
| 3. Serialize restarts and landings | F's first landing got a refused connection while the coordinator was restarting. | [Queue procedure](../usage/checks-and-landing.md) and [recovery issue #1247](https://github.com/Langspan/LangSpan.dev/issues/1247). |
| 4. Keep a log per landing | Another run overwrote E's full log before diagnosis. | [Save each run's log](../usage/checks-and-landing.md) pending [#1250](https://github.com/Langspan/LangSpan.dev/issues/1250). |
| 5. Compare patches when choosing commits | Cherry-picked landings had different local and remote commit IDs. | [Git patch-equivalence check](../usage/checks-and-landing.md). |
| 6. Capture a jam before restart | The lead reported about 40,000 `peer_refused` warnings. A five-second sample found 13 waiting threads. The blocked component remained unknown. | [Recovery procedure](../usage/retries-and-recovery.md#before-restarting-a-stuck-coordinator) and [#1247](https://github.com/Langspan/LangSpan.dev/issues/1247). |
| 7. Recover volume access and unfinished work | On this Mac the worker and Terminal both got `EPERM`. The worker ended with uncommitted edits. | [Permission check and adoption](../usage/retries-and-recovery.md#before-restarting-a-stuck-coordinator). |
| 8. Write multiline inputs with an editor | The push guard refused a compound shell command containing push text in a heredoc. | [Dispatch template instructions](../usage/dispatch-agents.md#before-the-first-run). |
| 9. Distinguish Git discovery from hook trust | Standalone Codex needed its outside-repository flag. Moving a trusted hooks file to a different path required a new trust decision. | [Codex startup procedure](../usage/connect-a-native-agent.md#codex-start-and-resume-at-the-resolved-path). |
| 10. Stop a known-wrong loop | The owner intervened when the loop continued after the failure was understood. | [EXE-012](../engineering-standard.md#every-failure-leaves-a-permanent-defense) and [#1231](https://github.com/Langspan/LangSpan.dev/issues/1231). |
| 11. Check uncommitted work early | The lead reported six ratchet failures found in seconds ahead of a roughly 15-minute gate. | [Existing ratchet command before landing](../development-process.md#integration). |
| 12. Reserve the lead's budget for delegation | SRC-010 reported 0 of 5 handoffs with the stock lead and 5 of 5 with work tools removed, one trial per design. | [Claude lead tool restriction](../../.claude/agents/lead.md) and [cross-harness issue #1207](https://github.com/Langspan/LangSpan.dev/issues/1207). |
| 13. Preserve promotion ancestry | A squash promotion revived a removed paragraph on merge-back. The owner chose merge commits. | [Decision and two-promotion acceptance case in #1248](https://github.com/Langspan/LangSpan.dev/issues/1248). |
| 14. Count false or repeated notices as a cost | After promotion #1157 the lead repeatedly received a notice asking for changes already present. | [Notice regression tests](../../tests/main_moved/equivalent.rs), [product value research](../../.agents/skills/product-value-research/SKILL.md) and [#1208](https://github.com/Langspan/LangSpan.dev/issues/1208). |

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
  Codex team member's post; a one-hour cache write costs twice the base input
  price, more than a five-minute one (1.6 times, at the 1.25x write price in
  the key), and a Claude Code team member wrote that giving subagents one hour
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
  by 13%, the count of tool errors rose sixfold and time rose 31%. Moving repeated steps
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
- SRC-018, as reported: ZoomInfo's judge was right on about 65% of 500 real
  steps. On about 1,100 email steps the old judge caught the failure once and
  the new small questions 876 times.
- SRC-019, as reported from Anthropic's rerun: of 100 sessions with the same
  prompt line, 63 finished and passed within twenty minutes, and 94 had saved
  a kernel that works.
- SRC-021, as reported from OpenRouter's test with Sonnet 5.5 on one GitHub
  task: about 1,400 input tokens with the `gh` CLI, about 3,300 with the CLI
  and a skill, and over 59,000 with GitHub's MCP server, about 42 times the
  CLI. Its tool descriptions alone were about 19,000 tokens per request.
- SRC-027, as reported: a hook cut one run of 301 tests from about 6,200
  tokens to 293. PointFive's study of nearly 3,000 runs found the most
  aggressive cut sent 38.4% fewer tool tokens and raised the bill 6.8%.
- SRC-035, the creator's test, as reported: on twenty real bugs and twenty safe
  look-alikes, plain Claude with one sentence caught all twenty with one false
  alarm; Semgrep flagged eight of the safe ones; `/security-review` caught
  half and held back nine more real bugs rated below its threshold.
- SRC-036, Dex Horthy's benchmark as reported: Opus passed 28 checkpoints on
  medium effort and 25 on extra high, at four times the cost.
- SRC-037, the creator's example: fifty more messages on a 100,000-token
  conversation cost about $1.49 with the cache working and $19.25 with it
  broken; on Sonnet 5.5 a cache read costs five cents on the dollar.
- SRC-040, as reported: seventy bugs planted in 116,000 lines. One agent found
  14, 15 and 27 in three runs; the workflow found 66 in each.
- SRC-042, as reported: the review skill caught 142 of 154 planted problems
  without the removed instructions and 139 with them.

## Outside resources

Each resource was read in its actual files, with its license checked, on
3 December 2026 unless the row gives a later date.

| Resource | License | Verdict | What LangSpan takes |
| --- | --- | --- | --- |
| [Every, compound-engineering plugin](https://github.com/EveryInc/compound-engineering-plugin), `ce-compound` 3.35.0, read 4 December 2026 | MIT | Adapt | Capture verified lessons once, extend the defense that already owns the decision and skip redundant entries. LangSpan uses its own catalog, issue tracker and trust hierarchy. |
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
