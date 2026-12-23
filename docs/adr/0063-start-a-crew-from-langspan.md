# ADR 0063: Start a swarm of agents from LangSpan

**Status:** Accepted, 3 December 2026: the owner gave the go-ahead to
build it, slice by slice. Proposed the same day, from the owner's design
review of the terminal interface. Revised 3 December 2026: swarm sessions run
interactively in terminal panes instead of headless, four gaps from
the engineering-knowledge review are added, "crew" becomes "swarm", and
Ember replaces Inchy. Builds on
[ADR 0009](0009-agent-messages-and-handoff.md) (messages and handoff),
[ADR 0048](0048-push-a-message-into-an-open-session.md) (pushing a message
into an open session),
[ADR 0059](0059-dispatch-agents-from-an-issue-queue.md) (starting headless
agents through fixed host command lines),
[ADR 0054](0054-landing-gate-declared-in-the-repository.md) (landing) and
[ADR 0040](0040-one-command-setup.md#terminal-setup-and-live) (the terminal
interface). The swarm launcher, its autonomy modes and its run view are
planned, in the slices below; slice 1 is issue #1144.

**Amended 23 December 2026.** The terminal interface and its interactive
control pane are gone. `langspan swarm start --goal` starts a run, the top
pane runs `langspan swarm view --follow`, `langspan swarm attach` goes to the
waiting agent, and `langspan swarm end` and `langspan swarm stop` end it. The
items below that describe keys, the start screen or motion are history.
Setup, `swarm start` and doctor share one list of what each tool needs.
`swarm start` offers to put right what is missing. LangSpan passes a yes to
Codex's hooks on to Codex only for the exact set it showed.

**Amended 4 December 2026.** The launcher and task ledger are on `trunk`. Use
*terminal interface* for the screen and keep `langspan live` as its alias.
Additional hosts, lifecycle actions and run limits retain proposed status until
each has its own evidence. The lead's brief explains the limits. Launch and ledger
operations must enforce the readiness, ownership and concurrency limits they can
observe. [Start a swarm](../feature-map.md#start-a-swarm)
[Task ledger](../feature-map.md#task-ledger)

Headless sessions may form a swarm for the task ledger. The lead starts it in
its registered workspace and workers join explicitly. The coordinator records
membership without launching processes or reserving panes. Headless runs share
the ledger transitions and the four-live, sixteen-total member limits with
interactive runs. Earlier swarm records replay as interactive.

## Context

This is how the owner works with several agents today:

1. Open a terminal, start an agent, tell it that it leads, and have it
   start LangSpan.
2. Open more terminals for the other agents wanted, such as a second
   Claude Code, Codex or Cursor. Each registers with LangSpan.
3. Give the lead the task and tell it to work with the registered
   sessions.
4. The sessions message each other, split the work, hand pieces over and
   work the task through. LangSpan can hold overlapping writes observed by
   its hooks.
5. Watch them.

The coordination already works: messages, handoffs, admissions, held edits
and landing. The labor is in steps 1–3: opening windows, getting every
session registered and explaining the swarm and how to work together, on
every task. Step 5 means switching between terminals.

An earlier draft of this record had LangSpan run a one-shot planner and
start one session per group of the plan. That made LangSpan the
orchestrator, which it isn't meant to be: the owner wants the lead agent to
plan, delegate and adapt as work proceeds.

The first version of this record started every swarm session headless.
Headless sessions can't ask the owner before a command, so the default
mode had to refuse whatever the owner's own settings would ask about, and
a separate Manual mode needed a permission-prompt adapter that was not yet
verified. The owner's own workflow uses interactive sessions. The revision
keeps that workflow and removes only the setup labor: LangSpan opens the
interactive sessions for the owner, in panes of the terminal the owner
already uses.

The owner considered building a LangSpan terminal application that hosts
each agent's interface, as some agent apps do. It was rejected: a terminal
emulator is a large product of its own, it does not move the
[mission's measures](../mission.md#what-success-means), and it asks
developers to give up a terminal they already use.

## Decision

**LangSpan can start a swarm: the owner picks the lead and the other agents;
LangSpan opens each agent's own interactive interface in a terminal pane,
registers and briefs every session, and shows the run beside them. The
owner gives the lead the task in its pane. The agents plan and work the
task through themselves. Starting a swarm this way is the default path, not
the only one: agents started by hand are coordinated exactly as before.**

1. **`langspan` is the front door.** Typing `langspan` opens the terminal
   interface, which is no longer called "Live". A machine not yet set up
   gets the setup guide first, then lands there. `langspan live` stays as
   an alias.
2. **Enter starts a swarm.** The start screen asks for the lead and the
   other agents (for example one more Claude Code and one Codex), how far the run
   goes and the autonomy mode. It remembers the last choice. Starting the
   swarm is the owner's approval; there is no plan review, because LangSpan
   doesn't plan.
3. **Each session runs interactively in its own pane.** LangSpan starts
   each agent's own terminal interface, not a headless mode, so the owner
   sees and can type into every session. A pane is only offered for an
   agent with a terminal interface: `claude`, `codex`, `cursor-agent` and
   `agy`. The Cursor and Antigravity editors keep joining through their
   existing hooks as sessions started by hand. (Cursor support was removed on
   23 December 2026, [ADR 0032](0032-cursor-adapter.md).)
4. **tmux is the pane engine, and the owner never needs to know tmux.**
   - Outside tmux, LangSpan runs its own tmux server with its own
     configuration. It never reads or changes the owner's `.tmux.conf`,
     key bindings or server.
   - Inside the owner's tmux, LangSpan opens the swarm as a new window in
     the owner's session, so tmux is never nested.
   - The layout is a control pane, which shows the run view, and one pane
     per agent in the swarm.
   - A swarm requires tmux. Setup checks for it and shows the exact install
     command for the platform. Starting a swarm without tmux stops with that
     command; there is no headless fallback for swarms. `dispatch`, the
     headless way ([ADR 0059](0059-dispatch-agents-from-an-issue-queue.md)),
     was removed on 23 December 2026.
5. **LangSpan registers and briefs every session before the owner types.**
   Existing shared-checkout admission and commit rules apply. Swarm
   membership grants no commit permission. The separate permission for
   unattended Codex commits in
   [ADR 0062](0062-codex-worker-commit-permission.md) was removed on
   23 December 2026. Each session is
   registered as part of the swarm before its first turn, and its output is
   recorded.
6. **Every session gets the same brief:** who is in the swarm and who
   leads, how to reach each other (`langspan message --to`, `handoff`),
   how far to take the work and the run's limits. The brief is fixed text
   from LangSpan; nothing from a repository or another agent is added to
   it. The brief also tells the lead:
   - to clear shared blockers before starting more agents;
   - to add an agent only for ready, independent work;
   - that the owner's swarm size is a maximum, not a target.
7. **The owner gives the lead the task in the lead's pane,** as today,
   with the agent's own features (paste, attachments, mentions). LangSpan
   records the task from that session.
8. **The swarm works the task through.** The sessions message each other,
   split the work and hand it over as they do today. Only the lead starts
   more sessions, so delegation can't recurse. Each new session opens as a
   new pane, up to the cap set in onboarding (4 by default). Closing an
   agent's pane removes that agent from the swarm, and LangSpan tells the
   lead. An agent that is stuck or has a question asks the lead; only the
   lead raises a question to the owner. A wait on another session's held
   edit is time-bounded, and the lead is told when it expires.
9. **A task ledger tracks the work.** The coordinator records each piece of
   the task as open, claimed, blocked, verified or done, with its owner and
   evidence. Sessions update it through the same application operations as
   every other interface. The run view shows progress from the ledger, and
   a restarted session rejoins from it.

   **Owner decision, 10 December 2026: late results.** A worker whose claim
   lapsed may still complete the task if nobody else has claimed it since.
   If another worker holds the task, or held it and completed it, the late
   result is refused, and the refusal names that worker
   ([issue #1197](https://github.com/Langspan/LangSpan.dev/issues/1197)).
   A claim made since also makes the result stale after its holder releases
   it: the refusal names that later claim, and the worker claims the task
   again to verify it. Each task counts its claims, so this holds on replay.
   Claims have no lease yet, so today the rule covers one case. The lead
   reopens or releases a worker's claim, and that worker later verifies the
   task. Only a task leaving claimed or blocked for open by someone other than
   its owner counts: reopening a verified or done task rejects its result, so
   its owner gets no late verify. Claim leases and task dependencies need their
   own design, in [#1414](https://github.com/Langspan/LangSpan.dev/issues/1414)
   (leases with expiry and fencing tokens) and
   [#1415](https://github.com/Langspan/LangSpan.dev/issues/1415) (dependencies);
   they are not part of
   [#1153](https://github.com/Langspan/LangSpan.dev/issues/1153). A late
   verify adds no event kind, so a build that lacks this rule can.t read a store
   holding one until compaction folds it into a snapshot. If a later release wrote the store, the earlier build
   refuses with [ADR 0038](0038-store-rollback.md)'s one line; a build with the
   same release version stops with an invalid persisted transition.

10. **The control pane shows when the owner is needed.** When any pane
    waits on the owner (a permission prompt, a question, or idle at its
    input), the control pane and the terminal's window title name it, and
    one key moves focus to that pane. The run view also shows each
    session's lane and current work, the messages between them, held edits
    and how far the run has got. The owner can message any session or the
    whole swarm, pause or stop the run. When the host reports a permission
    prompt, the coordinator keeps the session's still-live tool admissions
    through the wait. Completion, session exit and daemon restart retain
    their usual release or invalidation behavior. Clearing the prompt
    restores the original expiry deadline. An inferred wait leaves it alone.
11. **A swarm outlives its terminal window.** Closing the terminal detaches
    from the swarm; the sessions keep working, and `langspan` reattaches.
    When a run ends, its panes stay open for review until the owner closes
    them. Stop ends every agent process in the swarm. This replaces, for
    swarms, the rule that the terminal interface exits when its terminal
    closes.
12. **Sessions started by hand stay first-class.** They show in the
    control pane as outside participants: coordinated and messageable, but
    not part of the swarm. Adding a running session to a swarm is deferred.
13. **How far a run goes is chosen per run, and remembered:** when its
    checks pass; landed on the integration branch through LangSpan's gate;
    through to production by the repository's own CI/CD, which LangSpan
    watches and never replaces; and on through the backlog, taking the
    next ranked issue under the same limits. A run set to production merges
    its pull request once CI passes; starting the run that way is the
    owner's consent for that run. A checks-only run ends at verification; a
    landing run ends at the integration branch. If the selected workflow
    opens a promotion pull request, it stays open for review unless the
    owner chose production. Required human approvals and branch
    protections still apply. A backlog run ends when its scoped queue is
    empty or a limit is reached.
14. **A swarm can't approve its own checks.** If a run changed protected
    tests or check configuration, it stops at an open pull request for
    review, whatever was chosen in item 13. The merge gate runs the checks
    from the base revision, not the versions the swarm edited.

    **Amended 4 December 2026.** For production runs in this repository, Tier 1 gates
    the combined tree on `trunk`. Opening or merging the promotion requires a Tier 2
    pass on its exact tree. Merging also requires the reviews and GitHub checks for
    that head. A run that changes protected checks stops at an open pull request for
    independent review under the base's rules. Revisit if run consent alone permits a
    merge, an edited check approves its own run or concurrent launches exceed a run
    limit. [ADR 0054](0054-landing-gate-declared-in-the-repository.md)
    [Run limits](https://github.com/Langspan/LangSpan.dev/issues/1153)

15. **Two autonomy modes, chosen in onboarding and changeable per run:**
    - *Your settings* (the default): each session runs on the owner's own
      harness settings and allowlists, never bypass. A command those
      settings would ask about waits in that session's pane for the owner,
      and the control pane flags it (item 10). A long run waits at the
      prompt; the time spent waiting counts against the run's time limit.
    - *Fully autonomous*: sessions run in the host's bypass mode, so
      nothing asks. ADR 0059 refuses bypass for `dispatch`; for swarms it is
      allowed only when the owner chooses this mode, and the start screen
      says so.

    The Manual mode of the first version is dropped: the agent's own
    prompt in its pane gives the owner the same decision without an
    adapter.
16. **Every run has limits:** the most sessions at once, a time and a spend
    bound, stop when the integration branch goes red, and the backlog's
    scope (a label or milestone). A limit reached pauses the run and says
    why.
17. **Every run ends with a report:** what was accepted, what is still
    open, cost, time, sessions, and why the run stopped. The report feeds
    the Value tab's cost per accepted change.
18. **Each agent is offered for a swarm only after it passes its own
    acceptance evidence** (below). Until then it is not in the swarm picker.
19. **Swarms run on macOS, Linux and WSL.** On native Windows, sessions are
    started by hand, as today, because tmux is not native there
    ([ADR 0055](0055-windows.md)).
20. **Ember, the character, carries the run's state.** Ember replaces
    Weft and Inchy from earlier versions of this record and is also
    LangSpan's logo.
    - Ember is a deep-red pixel ant in flat blocks: one block body with a
      waist, bar eyes, six stub legs and two antennae whose tips are the
      status light. A side view walks, carries and builds the bridge. Ants
      coordinate through traces left for others to read, which is
      LangSpan's job, and a swarm of ants linking into a bridge is a span.
    - Ember's colour is deep red, kept apart from the rest of the brand
      palette. It is not Claude's orange, and Ember is not called a fire ant.
    - The tips are dim while resting, amber while the swarm forms, teal
      while working and when a piece ships, and amber with a raised sign
      when the run waits on the owner. Red is never the only signal, and a
      word in the interface always accompanies the colour.
    - It appears on the entry and home screens and as a small presence in a
      corner of the run view. It moves while work moves and stops when a
      pane waits on the owner. It never covers the lanes.
    - It has some personality (a blink, a hop when a piece ships, the
      bridge when a swarm forms), and it never speaks; words stay in the
      interface text beside it.
    - `LANGSPAN_NO_ANIMATION` and reduced-motion output keep every pose
      still, and terminals without colour show the state in words.
    - The front view at 16 px is the small mark, for example the favicon.
      On the website, Ember appears where the product appears (recordings,
      docs and setup), not in the homepage's first screen.
    - Before Ember ships as the brand mark, the name and mark are checked
      for trademarks and seen beside Claude Code's own mascot in a real
      terminal.
21. **Words people already use.** The interface and docs say *harness*
    for the tool that runs an agent (Claude Code, Codex, Cursor,
    Antigravity), *agent* for one running instance, *swarm* for the agents
    started together on one task, and *lead* for the agent given the task.
    They do not call LangSpan an orchestrator (the lead orchestrates;
    LangSpan coordinates) or a hive mind (each agent keeps its own harness
    and context).

### First-hook binding for agy

**Amended 6 December 2026.** For every host except agy, LangSpan mints the
session ID at launch and keeps the existing rebind rule. A host qualifies
for the supplied-ID contract only when a retained launch shows that it
accepts the ID and its first hook reports that same ID. The reservation's
`session_id` stays required for every host.

agy 1.5.25 reported an unknown `--conversation` ID as “not found” and
started a new conversation. With and without that flag, the first hook
carried agy's own `conversationId`. Both verdicts read “SUPPLIED ID NOT SEEN”.
[Capture and verdict](../evidence/swarm-host-agy/README.md)

For agy only, LangSpan reserves the member before launch but cannot impose
the reservation's ID on agy. The coordinator binds the first hook's
`conversationId` only if exactly one unbound agy reservation matches all
three values from the hook process's environment. `LANGSPAN_SWARM` must
name the reserved swarm, `LANGSPAN_SWARM_MEMBER` its member, and `TMUX_PANE`
the pane the launcher opened for that member. All four captured hook
processes had these variable names. The working directory, workspace path
and process tree cannot identify the member.
[Hook environment names](../evidence/swarm-host-agy/hook-env-names.jsonl)

With zero matches the hook binds nothing. Pane reuse can leave a stale
reservation matching the same swarm, member and pane. If several
reservations match, all stay unbound. In either case the owner still sees
the not-joined flag on each affected member. After a unique match the
session belongs to that member as for other hosts. Rebinding a later agy
conversation in the same pane is outside this exception until a capture
shows what agy reports. Land this amendment before any agy join code.

On 7 December 2026 an agy 1.5.25 member trusted in the same launch ran its
startup prompt with no hook, then sent `PreInvocation` without `SessionStart`
([issue #1347](https://github.com/Langspan/LangSpan.dev/issues/1347)). The
first hook that binds is therefore the first `SessionStart` or the first
`PreInvocation` of a prompt, the two hooks that deliver the brief. No other
hook binds, and a joined conversation's later prompts bind nothing.

agy registered at its first prompt in both runs. `SessionStart` and then
`PreInvocation` fired after submission, with “0 before prompt entry”.
That makes agy an `AtFirstPrompt` candidate under section 5(a) of the slice
plan. Marking it `AtFirstPrompt` still requires the retained join capture
specified by the guard in `src/swarm/hosts.rs`. Neither run showed a
permission event. Section 5(c) labels inferred permission waits “may be
asking you” for hosts without a permission hook. Neither run showed an
idle or `Stop` event. Whether to offer agy without an idle signal remains
open under section 5(d). [Slice 4 plan](../plans/0063-slice-4-more-harnesses.md)

### The lead starts without work tools

A start with an explicit goal (`/swarm <goal>` or `swarm start --goal TEXT`)
allows the lead to edit tracked files through normal write admission and to
delegate independent work. Claude Code gets Edit and Write in this mode.
Each worker gets a startup prompt and can wait for its own directed lead
message with `"$LANGSPAN_SWARM_CLI" brief SESSION --wait`. The launcher sets
that variable to its own executable's absolute path. The recipient and current
lead come from the joined swarm roster. Goal-free leads retain the
delegation policy below.

**Amended 10 December 2026
([issue #1207](https://github.com/Langspan/LangSpan.dev/issues/1207), slice 1).**
Item 6's brief only *tells* the lead to delegate. Prose is the weakest
layer; a tool restriction is stronger. So the launcher now starts the lead
without work tools where its host can remove them. Other members keep their
host's usual tools.

In SRC-010's trial, a stock lead handed off 0 of 5 tasks and reported all five
fixed, though no test group fully passed. A lead without work tools handed off
all 5 and fully passed one group. That was one run per design, so the benefit
across harnesses is not yet measured.

The lead still needs its shell: the brief's `langspan message`, `handoff`,
`task` and `swarm add` are shell commands, and the MCP server has no task or
`swarm add` tool. Per host:

- **Claude Code:** the lead's command adds `--tools Bash,Glob,Grep,Read` and
  `--disallowedTools` with K1's 21 denied tools (`DENIED_TOOLS` in
  `benchmarks/coordination/driver.py`) plus `Edit` and `Write`, as separate
  arguments at the end of the command. This limits the lead's built-in tools
  to Bash, Glob, Grep and Read.
  - What is verified: the K1 runs used `--tools` together with that deny list,
    with Claude Code 2.1.332 in print mode, and checked the tool list before
    turn 1 ([K1 rework](../evidence/k1-rework/README.md)). Their `--tools` set
    also included Edit and Write.
  - What is not verified: this exact list, Claude Code 2.1.337, an interactive
    pane, and the effect on MCP tools. The start notice says the mechanism is
    verified in print mode only and that its effect on MCP tools is
    unverified.
  - The shell stays: Claude Code can't deny every shell command except
    `langspan`, because a deny rule beats an allow rule. The person's Claude
    Code permissions therefore decide any other command, and the notice says
    that too.
- **Codex:** no restriction. Under `workspace-write`, the shell could not reach
  the coordinator socket ([capture](../evidence/swarm-host-codex-socket/README.md)),
  and no other setting is verified. The start says LangSpan can't remove the
  lead's edit and shell tools.
- **Antigravity:** no restriction. No setting that removes agy's tools is
  verified, and the start says so.

The notice is in the launch's `notices` and on the start screen for the chosen
lead. Codex and Antigravity remain offered as leads; refusing them would remove
documented starts.

**Amended 10 December 2026 (#1207, slice 2): the edit refusal.** On every
host, admission refuses the lead's write of a file the repository keeps, as
the `lead_write` outcome of `admit_tool`. That covers Edit, Write,
NotebookEdit, `apply_patch`, Antigravity's edit tools and a shell command's
named targets. It is the only enforcement for Codex and Antigravity leads and
a backstop for Claude Code.

- **Who is the lead:** the coordinator matches the session to the live lead
  of the running swarm in its workspace (`swarm::lead_write`, crate-private).
  An ended or stopped run, a worker and a session outside the swarm are
  admitted as before. The hook reads no roster.
- **Which files:** paths that Git doesn't ignore. That means tracked files
  and new files the repository would keep. Only a pane the launcher started
  (`LANGSPAN_SWARM`) runs `git check-ignore` and sends the ignored paths as
  `git_ignored` (capability `lead_writes`). Without that field the
  coordinator refuses nothing, so other sessions pay no Git call. Ignored
  files, such as `.context-audit` or scratch notes, stay the lead's. A path
  outside the root never reaches admission.
- **Literal paths:** the hook passes each path to `git check-ignore` as
  `./PATH`, so a file named like pathspec magic, such as `:/foo`, is checked
  as itself. A path Git would quote in its output is checked alone, by exit
  status.
- **When Git can't answer:** if the batch check fails or warns (an
  unreadable ignore file, a path Git rejects, or a timeout), the hook checks
  each path alone within the same budget. A path still unchecked counts as
  kept, and the refusal names it as unchecked. The coordinator doesn't
  canonicalize `git_ignored`, so a mismatch can only refuse more, never
  admit a kept file.
- **What it says:** the joined workers, idle ones first, then working ones,
  then ones waiting on the owner. Then any worker still starting. Then
  `langspan message WORKSPACE "TASK" --to SESSION --request-id ID` for the
  first and `langspan task add TITLE --session LEAD --request-id ID`. A test
  runs each printed command through the CLI.
- **No worker:** refused with `langspan swarm add --session LEAD --host
  claude-code --request-id ID`, which the lead's shell can always run. When
  the run has used its 16 members, no add can succeed, so the write is
  admitted rather than leaving the lead stuck.
- **Not covered:** a shell command whose targets LangSpan can't read, a lead
  session without the pane's variable, and the lead's host subagents, which
  are sessions of their own.

Later slices of #1207 are not built yet:

- recording the enforcement in the run;
- counts of tasks the lead handed off and did itself;
- a native interactive capture showing the lead delegated rather than edited.
  It also records the lead's launched tool list, including whether LangSpan's
  MCP tools are still offered under `--tools`.

### In slices

1. `langspan` opens the terminal interface; the "Live" name goes;
   `langspan live` stays as an alias.
2. Swarm start in tmux panes with Claude Code only: the start screen,
   registration and the brief, `langspan swarm start --lead HOST
   [--with HOST,...]` for use without the interface, the control pane, the
   waiting-pane flag and the jump key, and the task ledger.
3. The lead adds panes up to the cap, closing a pane removes its session,
   detach and reattach, and the end of a run.
4. Codex, `cursor-agent` and `agy`, each as it passes its acceptance
   evidence.
5. How far a run goes (land, production, backlog), the protected-check
   rule, the autonomy modes, the limits and the final report.
6. Ember in the terminal, then as the logo on the website and in docs.

## Consequences

- Starting agents from the interface adds a trust boundary. Before
  enabling it, document who may start a swarm, permitted brief content,
  session permissions, the tmux server LangSpan runs and the limits that
  stop it in the threat model.
- Swarms depend on tmux. An owner without it installs it once, and native
  Windows has no swarms.
- Interactive sessions let the owner answer each agent's own permission
  prompts, so the default mode no longer refuses what the owner's settings
  would ask about. The cost is that an unattended run in that mode stops at
  the first prompt until the owner answers or its time limit is reached.
- Fully autonomous is an explicit, visible choice that relaxes ADR 0059's
  refusal of bypass for swarms only.
- A swarm can merge to the default branch without the owner reviewing the
  pull request when the run is set to production. That is the owner's
  choice per run, and the repository's branch protection still applies.
  Item 14 stops a run that changed its own checks before it can merge.
- The quality of a run is the quality of the lead and the other agents. LangSpan's
  part is the same as for sessions started by hand: briefings, held edits,
  messages and the landing gate.
- Positioning holds: LangSpan coordinates the agents people run; a swarm is
  one way to start them. [Positioning](../positioning.md) says so.
- A spend bound needs accounting for every running session. Before offering
  a hard bound, demonstrate enforcement across concurrent sessions, missing
  usage reports and in-flight work. Report partial measurements as partial.
- Ember replaces the pixel logo as the brand mark, which changes the
  website, favicon, docs and the setup glint ([ADR 0040](0040-one-command-setup.md#terminal-setup-and-live)).

## Acceptance evidence

- For each agent before it is offered (item 18): in a fresh checkout,
  capture the real agent opened in a tmux pane joining the run, receiving
  the brief, exchanging a message with another agent in the swarm, and stopping.
  Show which operations each host actually performed.
- Capture a permission prompt in a pane that the owner answers, and one
  that waits while the control pane flags it and the jump key reaches it.
- Exercise the selected authority and stopping limits. Include a revoked
  worker permission, a full swarm, a red integration branch, a run that
  changed a protected test stopping at a pull request, and a production run
  waiting for required human review.
- Show detach and reattach with the swarm still working, inside and outside
  the owner's own tmux, with the owner's tmux configuration unchanged.
- Record a real terminal run before describing swarm startup as available.
  Include a keyboard-only path and reduced-motion output.

## Revisit when

- Owners want swarms without a lead, as peers on a shared task.
- Owners ask to add a session started by hand to a running swarm.
- Owners on native Windows ask for swarms.
- A swarm's results can be compared with hand-started sessions on the
  mission's measures (repair, relay, review effort).
