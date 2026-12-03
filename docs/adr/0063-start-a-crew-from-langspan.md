# ADR 0063: Start a crew of agents from LangSpan

**Status:** Proposed, 3 December 2026, from the owner's design review of
the terminal interface. Builds on [ADR 0009](0009-agent-messages-and-handoff.md)
(messages and handoff), [ADR 0048](0048-push-a-message-into-an-open-session.md)
(pushing a message into an open session),
[ADR 0059](0059-dispatch-agents-from-an-issue-queue.md) (starting headless
agents through fixed host command lines),
[ADR 0054](0054-landing-gate-declared-in-the-repository.md) (landing) and
[ADR 0040](0040-one-command-setup.md#terminal-setup-and-live) (the terminal
interface). The crew launcher, its autonomy modes and its run view are proposed.

## Context

This is how the owner works with several agents today:

1. Open a terminal, start an agent, tell it that it leads, and have it
   start LangSpan.
2. Open more terminals for the other agents wanted, such as a second
   Claude Code, Codex or Cursor. Each registers with LangSpan.
3. Give the lead the task and tell it to work with the registered
   sessions.
4. The sessions message each other, split the work, hand pieces over and
   work the task through. LangSpan can hold overlapping writes observed by its hooks.
5. Watch them.

The coordination already works: messages, handoffs, admissions, held edits
and landing. The labour is in steps 1–3, which mean opening windows,
getting every session registered and explaining the crew and how to work
together, on every task. Step 5 means switching between terminals.

An earlier draft of this record had LangSpan run a one-shot planner and
start one session per group of the plan. That made LangSpan the
orchestrator, which it isn't meant to be: the owner wants the lead agent to plan, delegate and adapt as work proceeds.

## Decision

**LangSpan can assemble a crew: the owner names the task, the lead and the
crew; LangSpan starts and registers every session, gives each the same
brief and shows the run while it is live. The agents plan and work the
task through themselves. It is an option; agents started by hand are
coordinated exactly as before.**

1. **`langspan` is the front door.** Typing `langspan` opens the terminal
   interface, which is no longer called "Live". A machine not yet set up
   gets the setup guide first, then lands there. `langspan live` stays as
   an alias.
2. **Enter starts a crew.** The home screen asks three things: the task,
   the lead (a detected harness with LangSpan's hooks) and the crew (for
   example one more Claude Code and one Codex). It remembers the last
   choice. Starting the crew is the owner's approval; there is no plan
   review, because LangSpan doesn't plan.
3. **LangSpan starts and registers the sessions.** Every session, the lead
   included, starts headless through `dispatch`'s fixed host command lines
   in this checkout. Existing shared-checkout admission and commit rules
   apply. Crew membership grants no commit permission. Unattended Codex
   commits still require the separate workspace permission and ownership
   checks in [ADR 0062](0062-codex-worker-commit-permission.md). Each is registered as part of the
   crew before its first turn, and its output is recorded.
4. **Every session gets the same brief:** the task, who is on the crew and
   who leads, how to reach each other (`langspan message --to`, `handoff`),
   how far to take the work and the run's limits. The lead also gets the
   task as its first instruction. The brief is fixed text from LangSpan
   plus the owner's task; nothing from a repository or another agent is
   added to it.
5. **The crew works the task through.** The sessions message each other,
   split the work and hand it over as they do today. The lead may start
   more sessions, up to the cap set in onboarding (4 by default). A worker
   that is stuck or has a question asks the lead; only the lead raises a
   question to the owner, which shows as a sign in the run view while the
   rest of the crew carries on.
6. **The run is live while it works.** The run view shows the crew as one:
   each session's lane and current work, the messages between them, held
   edits and how far the run has got. Questions and approval requests identify when the owner is needed. The
   owner can message any session or the whole crew (`--now` reaches an
   open session), pause or stop the run. Opening a session's own terminal
   is deferred.
7. **How far a run goes is chosen per run, and remembered:** when its
   checks pass; landed on the integration branch through LangSpan's gate;
   through to production by the repository's own CI/CD, which LangSpan
   watches and never replaces; and on through the backlog, taking the next
   ranked issue under the same limits. A run set to production merges its
   pull request once CI passes; starting the run that way is the owner's
   consent for that run. A checks-only run ends at verification; a landing
   run ends at the integration branch. If the selected workflow opens a
   promotion pull request, it stays open for review unless the owner chose
   production. Required human approvals and branch protections still apply.
   A backlog run ends when its scoped queue is empty or a limit is
   reached.
8. **Autonomy is chosen in onboarding, and can be changed per run:**
   - *Semi-autonomous* (the default): each session runs on the owner's own
     harness settings and allowlists, never bypass. A command those
     settings would ask about is refused, and the session tells the lead.
   - *Manual*: such a command waits, and LangSpan shows it to the owner to
     approve or deny. The proposed Claude Code adapter uses its permission prompt
     tool, served by LangSpan's MCP server. Offer Manual on a host only
     after verifying that approval, denial and a missing response are
     honored by a real headless session.
   - *Fully autonomous*: sessions run in the host's bypass mode, so nothing
     asks. ADR 0059 refuses bypass for `dispatch`; for crews it is allowed
     only when the owner chooses this mode, and the start screen says so.
9. **Every run has limits:** the most sessions at once, a time and a spend
   bound, stop when the integration branch goes red, and the backlog's
   scope (a label or milestone). A limit reached pauses the run and says
   why.
10. **Weft**, the mascot, appears at moments of the run: napping on the
   home screen, weaving while the crew assembles, holding a sign when a run
   stops for the owner, a hop when a piece ships. `LANGSPAN_NO_ANIMATION`
   keeps every pose still.

### In slices

1. `langspan` opens the terminal interface; the "Live" name goes;
   `langspan live` stays as an alias.
2. `langspan crew start --task TEXT --lead HOST [--with HOST,...]`: starts,
   registers and briefs the sessions, recorded, usable without the
   interface.
3. The interface: Enter to start a crew, and the run view.
4. How far a run goes (land, production, backlog), the autonomy modes and
   the limits.
5. Weft.

## Consequences

- Starting agents from the interface would add a trust boundary. Before
  enabling it, document who may start a crew, permitted brief content,
  session permissions and the limits that stop it in the threat model.
- Headless sessions can't ask the owner before a command in their own
  terminal. Semi-autonomous refuses what the owner's settings would ask
  about, Manual routes it to the owner, and Fully autonomous is an explicit,
  visible choice that relaxes ADR 0059's refusal of bypass for crews only.
- A crew can merge to the default branch without the owner reviewing the
  pull request when the run is set to production. That is the owner's
  choice per run, and the repository's branch protection still applies.
- The quality of a run is the quality of the lead and the crew. LangSpan's
  part is the same as for sessions started by hand: briefings, held edits,
  messages and the landing gate.
- Positioning holds: LangSpan coordinates the agents people run; a crew is
  an optional way to start them. [Positioning](../positioning.md) says so.
- A spend bound needs accounting for every running session. Before offering
  a hard bound, demonstrate enforcement across concurrent sessions, missing
  usage reports and in-flight work. Report partial measurements as partial.

## Acceptance evidence

- In a fresh checkout, capture a supported headless lead and worker joining
  the same run, receiving the brief, exchanging a message, and stopping.
  Show which operations each host actually performed.
- Exercise the selected authority and stopping limits. Include a manual
  denial, a revoked worker permission, a full crew, a red integration
  branch and a production run waiting for required human review.
- Record a real terminal run before describing crew startup as available.
  Include a keyboard-only path and reduced-motion output.

## Revisit when

- Owners ask to type into a worker session often enough to justify hosting
  sessions in terminal panes.
- Owners want crews without a lead, as peers on a shared task.
- A crew's results can be compared with hand-started sessions on the
  mission's measures (repair, relay, review effort).
