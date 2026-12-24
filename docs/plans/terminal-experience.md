# Plan: the terminal experience, from first run to Live

**Superseded on 23 December 2026.** LangSpan no longer has a terminal
interface; see [ADR 0040](../adr/0040-one-command-setup.md).

Refs #1064 (`fix/onboarding-monochrome-logo`). Builds on the inline setup menus
and `langspan live` in that pull request. This is a design plan with
wireframes; it changes no code. Each slice below is a separate pull request.

## Goal

A developer who has never used LangSpan runs one command in a checkout and,
without reading docs, reaches a **Verified** agent connection and sees one
hold. They can tell three states apart: settings **Saved**, hook
**Observed**, MCP briefing **Verified**. That is the bar the
[native terminal review](https://github.com/Langspan/LangSpan.dev/blob/cc76ecdaf865a8d863ac21afc47f0c5c108ee401/docs/evidence/native-terminal/README.md) sets: at least
four of five uncoached developers complete each task, and all five distinguish
the three states.

The reference points are terminal products people already know how to drive:

- Claude Code's first run: one decision per screen, a short welcome, a
  trust step, then straight into work.
- Warp and the Charm tools (`gum`, `huh`): framed inline prompts, a visible
  default, and finished steps that stay readable in scrollback.
- `lazygit` and `k9s`: a full-screen view with a section rail, a list and a
  detail pane, and one keymap shown at the bottom.

## What exists today

The shipped guide (release 0.40.0, captured in a pseudo-terminal at 100 × 34
with a fresh home and Claude Code and Codex installed) prints the 7-row Braille
mark, then a numbered prompt:

```text
      ⢀⣠⡄
  ⢀⣠⡴⢞⣫⡵⢞⣫⠵⠂
 ⢰⡟⣵⢾⣫⡵⢞⡫⢥⣄⡀
 ⠸⣧⡻⢦⣅⡀⠈⢙⠳⣮⢻⡆   LangSpan setup
   ⠙⢓⣪⡵⢞⣫⡷⢟⣼⠇
  ⠠⢖⣫⡵⢞⣫⡵⠞⠋⠁
     ⠘⠋⠁
Connected agents can see who is working on the same files.
  1  Set up Claude Code and Codex (detected here)
     Includes LangSpan's Claude Code status line.
  2  Choose agents myself
Choice [1] (q to quit) >
```

Choosing `2` asks for typed names or numbers:

```text
Choose agents
  1  Claude Code   Detected
  2  Codex         Detected
  3  Cursor        Not detected
  4  Antigravity   Not detected
Enter names or numbers separated by commas.
Agents (q to quit) >
```

Pull request #1064 replaces the typed prompts with arrow-key menus
(`src/cli/setup/inline.rs`) behind `langspan setup --interactive`, adds a
connection wait loop (`native.rs`) and a full-screen `langspan live`
(`src/cli/live.rs`). What the menus still lack:

1. **No sense of progress.** Each menu is a bold title and `>` rows. Nothing
   says which step this is, how many remain, or what Enter will do.
2. **The mark costs 7 rows on every run.** On a returning run it pushes the
   decision below the fold of a short terminal. With `NO_COLOR` the coral and
   slate ribbons merge into one shape.
3. **Finished steps vanish.** The menus clear themselves, so scrollback holds
   no record of what was chosen and written.
4. **Waiting is passive.** "Waiting for the agent" offers "Continue setup" and
   "Exit and resume later" but doesn't show the three states changing, or the
   exact thing to do in the agent.
5. **The first result is a menu.** After setup the guide offers "Open LangSpan
   Live / More actions / Done". The developer hasn't yet seen what a hold
   looks like.
6. **Two keymaps.** Setup uses `Esc` to exit or go back and `q` to quit; Live
   uses `Tab`, `/` and `?`. Hints are plain text in the same weight as
   content.

## Principles

1. **Inline for setup, full screen for Live.** Setup draws in place and leaves
   a readable record. Live is a place you work in, so it takes the screen.
2. **One decision per screen, with the default already chosen.** Enter always
   does the expected thing. Every screen names that action in its footer.
3. **Show where you are.** Every setup screen has a step label (`2 of 5`) and a
   title that is a verb phrase.
4. **Collapse, don't clear.** A finished step becomes one `✓` line with its
   result, so scrollback reads as a receipt of the run.
5. **Make waiting active.** A wait shows the states as a checklist that ticks
   on its own, the exact step to take, and how to leave and resume.
6. **Show a hold before saying done.** The last step offers the no-agent demo
   so the developer sees a refusal and its holder in the terminal.
7. **Meaning never rides on color alone.** Every state has a glyph and a word;
   `NO_COLOR`, monochrome themes and screen readers get the same information.
8. **The mark is earned once.** The full mark appears on the first run only.

## Visual system

### Glyphs

Each glyph has an ASCII fallback, used when the locale is not UTF-8 or
`TERM=dumb`.

| Meaning | Glyph | ASCII | Words always next to it |
| --- | --- | --- | --- |
| Done, Verified, Saved | `✓` | `[ok]` | the state word |
| In progress, Waiting | `◌` (animated `◐◓◑◒` when motion is on) | `[..]` | `Waiting` |
| Observed (part way) | `●` | `[~]` | `Observed` |
| Refused, failed | `✗` | `[!!]` | the reason |
| Current row | `›` | `>` | |
| Selected / not selected | `◉` / `○` | `[x]` / `[ ]` | |
| Step separator | `─` | `-` | |

### Color roles

Color reinforces a word; it never replaces one.

| Role | Truecolor | 256-color | 16-color |
| --- | --- | --- | --- |
| Focus and primary action (coral) | `#D87859` | 173 | yellow |
| Verified, Saved, Create | green | 71 | green |
| Waiting, Update, Needs setup | amber | 179 | yellow |
| Refused, Remove | red | 167 | red |
| Hints, paths, secondary text | dim | 245 | default, dim |

`NO_COLOR` turns all of it off. The step label, glyphs and words carry the
meaning on their own.

### The mark

| Run | Treatment |
| --- | --- |
| First run in this home, wide terminal (≥ 80 columns, ≥ 24 rows) | Full Braille weave, title to its right, one line of purpose under it. |
| Returning run, or a short terminal | One line: `◆ LangSpan` in coral, then the purpose. |
| `NO_COLOR` or a monochrome theme | The weave in the foreground color only, drawn from the single-ribbon outline so the two ribbons don't merge into a blob. |
| ASCII locale or `TERM=dumb` | `LangSpan setup`, bold where supported. |

The record of "first run" is the absence of a LangSpan state directory, which
the guide already reads.

### Motion

At most two moving things: the mark draws in over 420 ms (7 rows, 60 ms each,
as today), and a waiting spinner turns every 120 ms. Both stop under `CI`,
`LANGSPAN_NO_ANIMATION`, or when stdout is not a terminal. Nothing else moves.

### Width

Setup screens are designed at 80 columns and must fit 58 (the current
`inline::supported` minimum). Live designs at 120 and 80, and has a stacked
layout under 80.

## Setup flow

The guide has five steps. Steps the developer doesn't need are skipped and the
counter shrinks (`1 of 4`).

1. Choose agents.
2. Review changes.
3. Connect.
4. Set up landing (skipped outside a checkout, or when the checkout already
   has a landing policy).
5. See a hold (optional).

### First run welcome

```text
      ⢀⣠⡄
  ⢀⣠⡴⢞⣫⡵⢞⣫⠵⠂
 ⢰⡟⣵⢾⣫⡵⢞⡫⢥⣄⡀    LangSpan
 ⠸⣧⡻⢦⣅⡀⠈⢙⠳⣮⢻⡆    The shipping layer for AI coding agents
   ⠙⢓⣪⡵⢞⣫⡷⢟⣼⠇
  ⠠⢖⣫⡵⢞⣫⡵⠞⠋⠁    Checkout  ~/src/acme/api  (main)
     ⠘⠋⠁         Agents    Claude Code, Codex detected

  This guide connects your agents to one coordinator, so each sees
  the others' work and overlapping edits are held. About 2 minutes.

  › Start                                                  Enter
    Not now                                                    q
```

The welcome states the checkout and the detected agents before asking
anything, so the developer can see the guide looked at the right place.

### Step 1 of 5: choose agents

```text
◆ LangSpan  ─────────────────────────────────────────  1 of 5

  Choose agents to connect

  › ◉ Claude Code     Detected · status line included
    ◉ Codex           Detected · trust its hooks with /hooks
    ○ Cursor          Not detected
    ○ Antigravity     Not detected
    ○ Hermes          Profile hooks · only when named

  ↑↓ move   space select   enter review 2 agents   esc back   q quit
```

- Detected agents start selected. The footer names the count, so Enter's
  effect is visible before pressing it.
- The second column holds the one fact that matters for each agent, so the
  Codex trust step is visible before it surprises anyone.
- At 100 columns or more, a right-hand panel shows what selecting the current
  row writes (hooks, MCP entry, optional skill), as the pull request's wide
  layout already does for Live.
- Enter with nothing selected shows `Select at least one agent` in the footer
  instead of doing nothing.

When the step finishes it collapses to one line:

```text
✓ Agents        Claude Code, Codex
```

### Step 2 of 5: review changes

```text
◆ LangSpan  ─────────────────────────────────────────  2 of 5

  Review changes

  Claude Code   2 files
    Update  ~/.claude/settings.json      hooks for 10 events
    Update  ~/.claude.json               MCP server "langspan"
  Codex         2 files
    Create  ~/.codex/hooks.json          hooks for 6 events
    Update  ~/.codex/config.toml         MCP server "langspan"
  Coordinator
    Create  ~/Library/LaunchAgents/dev.langspan.coordinator.plist
            starts at login, state in ~/.local/state/langspan

  Nothing is written until you apply. Every change is undone by
  langspan uninstall.

  › Apply 5 changes                                        Enter
    Show the exact edits                                       d
    Back                                                     esc
```

- Grouped by agent, with the action word (`Create`, `Update`) colored and
  aligned, and the purpose of each file in plain words.
- `d` prints the existing unified diff from `plan.diff()` into scrollback
  above the menu, then returns to the same menu.
- The undo sentence answers the question people ask before approving a tool
  that edits their configuration.

Applying prints one line per file as it lands, then collapses:

```text
✓ Changes       5 applied · coordinator started
```

### Step 3 of 5: connect

This is the step the review measures, so it gets the most care.

```text
◆ LangSpan  ─────────────────────────────────────────  3 of 5

  Connect Claude Code

  In a new terminal, start a fresh session in this checkout:

    cd ~/src/acme/api && claude                       c  copy

  Then ask it: "Use langspan_brief. Who is working here?"

    ✓ Saved       settings written
    ◐ Observed    waiting for the first hook from a new session
    ○ Verified    waiting for an MCP briefing

  The list updates on its own. Leave now and run langspan again
  to pick up where you left off.

  enter skip this agent   esc back   q leave and resume later
```

As receipts arrive, rows tick without a key press, using the pull request's
existing `changed` poll:

```text
    ✓ Saved       settings written
    ✓ Observed    hook from session 3f2a, 14:02:31
    ✓ Verified    briefing answered, 14:02:44
```

- The command to run is shown in full and `c` copies it (OSC 52 where the
  terminal supports it, otherwise the line stays selectable).
- Each state has its own row with a timestamp, which is how a developer
  learns the difference between the three.
- Codex gets one extra line: `Trust LangSpan's hooks with /hooks first.`
- If Claude Code has never started, the step says so first: `Start Claude
  Code once so it creates its MCP settings, then come back here.`

Collapsed:

```text
✓ Claude Code   Verified in this checkout
✓ Codex         Observed · briefing not yet seen
```

### Step 4 of 5: set up landing

This is `langspan setup repository` (`src/cli/setup/repository.rs`) brought
into the guide. Today it is a run of typed prompts (`Integration branch [trunk]
or q to skip >`, `Landing check [use suggested] or q to skip >`). The step
shows the same facts and asks one question at a time, with the suggestion
already filled in.

```text
◆ LangSpan  ─────────────────────────────────────────  4 of 5

  Set up landing

  Agents land their commits on an integration branch after one
  check passes, and you promote that branch to main.

    Remote        origin
    Release       main  (the Git host's default branch)
    Integration   trunk  exists locally
    Check         sh scripts/check.sh  (tracked on trunk)

  › Use these settings                                      Enter
    Change the integration branch                               b
    Change the check command                                    c
    Skip for now                                                s
```

Choosing `c` opens one line of input in place, with the suggestion as the
starting text:

```text
  Check command  sh scripts/check.sh█
                 enter save   esc keep the suggestion
                 For spaces or special characters, use a JSON list
                 such as ["make","check all"].
```

Then the file to write, the same way step 2 shows files:

```text
  Create  .langspan/land.json   {"version":1,"onto":"trunk","gate":["sh","scripts/check.sh"]}
          Commit this file on trunk; landings read the committed policy.

  › Write .langspan/land.json                               Enter
    Back                                                      esc
```

When the checkout has no Git remote, the step says what's missing and moves
on: `Gated landing needs a Git remote. Add one, then run langspan setup
repository.` When a policy exists, it shows the committed values and offers
`Keep` or `Review`.

Collapsed:

```text
✓ Landing       trunk · sh scripts/check.sh · .langspan/land.json created
```

### Step 5 of 5: see a hold

```text
◆ LangSpan  ─────────────────────────────────────────  5 of 5

  See a hold

  Two example sessions edit one file. LangSpan refuses the second
  edit and names the first. Nothing in your checkout changes.

  › Run the example                                         Enter
    Skip                                                        s
```

Running it prints the existing `langspan demo` transcript inline, with the
refusal line highlighted:

```text
  session-a  edits  src/total.sh            admitted
  session-b  edits  src/total.sh            ✗ refused
             held by session-a · edit proposed 2 s ago
             retry after session-a saves, or ask it
```

### Done

```text
✓ Agents        Claude Code, Codex
✓ Changes       5 applied · coordinator started
✓ Claude Code   Verified in this checkout
✓ Codex         Observed · briefing not yet seen
✓ Landing       trunk · sh scripts/check.sh · .langspan/land.json created
✓ Example       a hold, and who held it

  You're set up. Next:

    langspan live              watch holds and landings here
    langspan land              land your session's commits on trunk
    langspan doctor            check everything again later

  › Open LangSpan Live                                      Enter
    Done                                                        q
```

The receipt lines stay in scrollback after the guide exits.

### Returning run

```text
◆ LangSpan  ~/src/acme/api

  ✓ Claude Code   Verified in this checkout
  ◐ Codex         Observed · briefing not yet seen

  › Finish connecting Codex                                 Enter
    Open LangSpan Live                                          l
    Change agents                                               a
    More                                                        m
```

The pull request's `resume` already finds these receipts; this screen
shows them as states rather than a menu label.

### Edge states

Every one of these names the problem and one next step.

```text
◆ LangSpan

  This folder isn't in a Git repository.
  Setup still saves agent settings; connection is checked in a checkout.

  › Continue without a checkout                             Enter
    Quit and cd into one                                        q
```

```text
◆ LangSpan  ─────────────────────────────────────────  1 of 5

  No coding agent found on this computer.
  LangSpan works with Claude Code, Codex, Cursor and Antigravity.

  › ○ Claude Code     Not detected · choose to set up anyway
    ...
```

```text
  ✗ Coordinator    not reachable at ~/.local/state/langspan
                   run langspan doctor to see why
```

At 58 columns the second column moves under each row:

```text
◆ LangSpan ──────────────────── 1 of 5
  Choose agents to connect
  › ◉ Claude Code
      Detected · status line
    ◉ Codex
      Detected · trust /hooks
  ↑↓ space enter  esc  q
```

With `NO_COLOR` and an ASCII locale:

```text
LangSpan setup ------------------------- 3 of 5
  Connect Claude Code
    [ok] Saved       settings written
    [..] Observed    waiting for the first hook from a new session
    [ ]  Verified    waiting for an MCP briefing
```

## Live

Live keeps the pull request's sections and reads; the changes are layout and
emphasis.

### Wide (120 columns)

```text
◆ LangSpan Live   ~/src/acme/api · trunk          ● coordinator · 2 agents
─────────────────────────────────────────────────────────────────────────────
 Needs attention     │ Refusals                    │ Details
 › 1 Refusals     2  │ › src/session.rs   14:02   │ src/session.rs
   2 Queue        0  │   src/store.rs     13:58   │ Refused  14:02:31
   3 Holds        1  │                             │ Session  codex 9c1e
                     │                             │ Holder   claude 3f2a
 Work                │                             │          edit proposed
   4 Agents       2  │                             │          40 s before
   5 Workspaces   1  │                             │
   6 Activity        │                             │ Next
                     │                             │ The hold ends when
                     │                             │ claude 3f2a saves.
                     │                             │ c copies: langspan
                     │                             │ message api "…"
                     │                             │ src/session.rs
─────────────────────────────────────────────────────────────────────────────
 1-6 section  ↑↓ select  enter details  / filter  c copy  ? keys  q quit
```

- A section rail with counts replaces the tab row, grouped into "Needs
  attention" (Refusals, Holds) and "Work".
- Live opens on the Overview, as the pull request now does.
- The detail pane ends with a "Next" line: what resolves the row, and the
  command that does it, which `c` copies. Live stays read-only; it never
  sends a message or changes state itself.

### Narrow (80 columns)

```text
◆ Live  ~/src/acme/api                         ● 2 agents
 Refusals 2 · Holds 1 · Agents 2 · Queue 0
─────────────────────────────────────────────────────────
 › src/session.rs        refused 14:02   held by claude
   src/store.rs          refused 13:58   held by codex
─────────────────────────────────────────────────────────
 tab section  ↑↓  enter details  ? keys  q quit
```

### Empty states teach

```text
 Refusals
   No refusals in the last hour.
   When two agents edit the same lines, the second is held here
   with the name of the first.
```

### Every Live screen

Live has seven sections: Overview, which it opens on, then Refusals, Queue,
Active holds, Agents, Workspaces and Activity (`SECTIONS` in
`src/cli/live.rs`), and four modes: browse, filter, details and help. It refreshes every 2 seconds and
marks data older than 6 seconds as stale. Each row is one text label
(`Row { key, label }` in `src/dashboard/terminal.rs`). The wireframes below
need a few typed fields per row (path, session, holder, time, state), so
slice 7 adds them to `Row` from the snapshot the coordinator already returns.
The labels stay as the text a screen reader hears.

All screens below are 100 columns wide unless marked.

#### Starting up

```text
◆ LangSpan Live   ~/src/acme/api
──────────────────────────────────────────────────────────────────────────────────
   ◐ Connecting to the coordinator at ~/.local/state/langspan
──────────────────────────────────────────────────────────────────────────────────
 q quit
```

#### Coordinator not reachable

```text
◆ LangSpan Live   ~/src/acme/api                              ✗ coordinator down
──────────────────────────────────────────────────────────────────────────────────
   ✗ The coordinator at ~/.local/state/langspan is not running.
     Agents in this checkout are not coordinated until it starts.

     Start it        langspan daemon                                    c copy
     Find out why    langspan doctor

   Live retries every 2 seconds and shows the last data it read below.
──────────────────────────────────────────────────────────────────────────────────
 r retry now  ? keys  q quit
```

#### 0 Overview

Live opens here. The overview answers "does anything need me?" first, then
"who is working?", then "what just happened?".

```text
◆ LangSpan Live   ~/src/acme/api · trunk                 ● coordinator · 2 agents
──────────────────────────────────────────────────────────────────────────────────
 › 0 Overview        │ Needs attention                                    2
                     │   ✗ src/session.rs  codex 9c1e held by claude 3f2a  14:02
 Needs attention     │   ◐ queue  claude 3f2a  3 commits · checking        14:05
   1 Refusals     2  │
   2 Queue        1  │ Agents                                             2
   3 Holds        1  │   ● claude 3f2a  Claude Code  editing src/session.rs
                     │   ● codex 9c1e   Codex        refused on src/session.rs
 Work                │
   4 Agents       2  │ Recent activity                                     
   5 Workspaces   1  │   14:02:44  briefing delivered   claude 3f2a
   6 Activity        │   14:02:31  refused              codex 9c1e
                     │   14:02:12  edit admitted        claude 3f2a
──────────────────────────────────────────────────────────────────────────────────
 0-6 section  ↑↓ select  enter open  ? keys  q quit
```

When nothing needs attention, that block reads `Nothing needs you. 2 agents
working.` in green, so a calm state is visible at a glance.

#### 1 Refusals

```text
◆ LangSpan Live   ~/src/acme/api · trunk                 ● coordinator · 2 agents
──────────────────────────────────────────────────────────────────────────────────
 Needs attention     │ Refusals · last hour             │ Details
 › 1 Refusals     2  │ › 14:02  src/session.rs          │ src/session.rs  lines 40–58
   2 Queue        1  │          codex 9c1e · held by    │ Refused   14:02:31, 40 s ago
   3 Holds        1  │          claude 3f2a             │ Kind      overlapping edit
                     │   13:58  src/store.rs            │ Session   codex 9c1e
 Work                │          claude 3f2a · stale     │ Holder    claude 3f2a
   4 Agents       2  │          source                  │           edit proposed 14:01:51
   5 Workspaces   1  │                                  │
   6 Activity        │                                  │ Next
                     │                                  │ The hold ends when claude
                     │                                  │ 3f2a saves or its lease ends.
                     │                                  │ To ask it, c copies:
                     │                                  │ langspan message api "Please
                     │                                  │ save session.rs" src/session.rs
──────────────────────────────────────────────────────────────────────────────────
 1-6 section  ↑↓ select  enter full details  / filter  c copy  ? keys  q quit
```

Each row names the file, the time, the refused session and who held it, so
the "Investigate" task in the review needs no key press.

#### 2 Queue

```text
 Needs attention     │ Landing queue · onto trunk       │ Details
   1 Refusals     2  │ › 1  claude 3f2a  3 commits      │ Turn      claude 3f2a, 1st
 › 2 Queue        1  │      ◐ checking  sh scripts/…    │ Commits   a1b2c3d fix retry
   3 Holds        1  │                                  │           d4e5f6a add test
                     │                                  │           0f9e8d7 docs
                     │                                  │ Check     sh scripts/check.sh
                     │                                  │           started 14:05:10
                     │                                  │ Next
                     │                                  │ Lands when the check passes.
                     │                                  │ Then: langspan promote
```

States use the same words as `langspan land`: `waiting for the turn`,
`checking`, `landed`, `check failed`. A failed check shows the gate's exit
code and where its output is.

#### 3 Holds

```text
 Needs attention     │ Active holds                     │ Details
   1 Refusals     2  │ › src/session.rs                 │ src/session.rs  lines 40–58
   2 Queue        1  │      claude 3f2a · 1 m 12 s      │ Holder    claude 3f2a
 › 3 Holds        1  │                                  │ Since     14:01:51
                     │                                  │ Waiting   codex 9c1e refused
                     │                                  │           once
                     │                                  │ Next
                     │                                  │ The hold is released when the
                     │                                  │ edit is saved or rejected.
```

#### 4 Agents

```text
 Work                │ Agents                           │ Details
 › 4 Agents       2  │ › ● claude 3f2a   Claude Code    │ Claude Code  session 3f2a
   5 Workspaces   1  │     editing src/session.rs       │ Workspace    api (shared)
   6 Activity        │   ● codex 9c1e    Codex          │ Last event   14:02:40, 5 s ago
                     │     refused on src/session.rs    │ Holding      src/session.rs
                     │   ○ cursor 77ab   Cursor         │ Intent       "fix session
                     │     idle 12 m                    │              refresh"
```

`●` marks an agent with an event in the last 2 minutes; `○` an idle one. The
word next to it says which.

#### 5 Workspaces

```text
 Work                │ Workspaces                       │ Details
   4 Agents       2  │ › api  ~/src/acme/api            │ api
 › 5 Workspaces   1  │     shared checkout · 2 agents   │ Root      ~/src/acme/api
   6 Activity        │                                  │ Mode      one shared checkout
                     │                                  │ Agents    claude 3f2a, codex 9c1e
                     │                                  │ Landing   onto trunk, gate
                     │                                  │           sh scripts/check.sh
```

#### 6 Activity

```text
 Work                │ Activity · newest first          │ Details
   4 Agents       2  │ › #4812 14:02:44 briefing        │ #4812  briefing delivered
   5 Workspaces   1  │         claude 3f2a              │ Session   claude 3f2a
 › 6 Activity        │   #4811 14:02:31 refused         │ Tool      langspan_brief
                     │         codex 9c1e · session.rs  │ Time      14:02:44
                     │   #4810 14:02:12 edit admitted   │
                     │         claude 3f2a · session.rs │
```

A new row appears at the top in coral for one refresh, then turns to the
normal text color. Under reduced motion it appears with no highlight. The
pull request's `changed` set already tracks which rows are new.

#### Filter

```text
 Needs attention     │ Refusals · filter: session█      │
 › 1 Refusals   1/2  │ › 14:02  src/session.rs          │
──────────────────────────────────────────────────────────────────────────────────
 type to filter  enter keep  esc clear
```

The section count shows matches over total while a filter is on.

#### Full details

`Enter` opens the selected row's details across the whole body, for long
paths and on narrow terminals. `↑↓` and `PgUp` `PgDn` scroll; `esc` returns to
the same row.

```text
◆ LangSpan Live › Refusals › src/session.rs
──────────────────────────────────────────────────────────────────────────────────
 src/session.rs  lines 40–58
 Refused   14:02:31, 40 s ago          Kind     overlapping edit
 Session   codex 9c1e (Codex)          Holder   claude 3f2a (Claude Code)

 What happened
 codex 9c1e proposed an edit to lines 40–58. claude 3f2a proposed an edit to the
 same lines 40 s earlier and hasn't saved it, so codex 9c1e's edit was held.

 Next
 The hold ends when claude 3f2a saves or its lease ends. codex 9c1e can retry
 then; its briefing names the change.
──────────────────────────────────────────────────────────────────────────────────
 ↑↓ scroll  c copy path  esc back  q quit
```

#### Help

`?` opens help over the body. It lists the keys for the current screen and
the two ways out of Live that exist today.

```text
┌ Keys ───────────────────────────────────────────────┐
│  0          overview                                │
│  1-6        jump to a section                       │
│  tab ⇧tab   next or previous section                │
│  ↑↓  jk     move                                    │
│  enter      full details                            │
│  /          filter this section                     │
│  c          copy the command or path shown          │
│  esc        back, or clear the filter               │
│  q          quit                                    │
│                                                     │
│  s          open setup                              │
│  w          open the browser dashboard              │
└──────────────────────────────────────── esc close ──┘
```

#### Stale data

When the last good read is older than 6 seconds, the header says so and the
body dims. Nothing is hidden.

```text
◆ LangSpan Live   ~/src/acme/api            ◌ last update 14 s ago · retrying
```

#### Too small

Below 58 × 14, Live doesn't draw a broken layout:

```text
LangSpan Live needs at least 58 × 14.
This terminal is 50 × 12.
Run langspan status for a text summary.
```

#### Narrow (60 columns)

The rail becomes one line of section names with counts, and details open full
screen.

```text
◆ Live  ~/src/acme/api              ● 2 agents
 Ref 2 · Queue 1 · Holds 1 · Agents 2 · Ws 1 · Act
──────────────────────────────────────────────────
 › 14:02  src/session.rs
          codex 9c1e · held by claude 3f2a
   13:58  src/store.rs
          claude 3f2a · stale source
──────────────────────────────────────────────────
 1-6  ↑↓  enter details  ? keys  q quit
```

## One keymap

Setup and Live share these keys. The footer always shows the ones that work
on the current screen, in dim text, with the Enter action named.

| Key | Action |
| --- | --- |
| `↑` `↓` or `k` `j` | Move |
| `space` | Select or clear (lists with choices) |
| `enter` | The default action, named in the footer |
| `esc` | Back one step; at the first step, leave |
| `q` or `ctrl-c` | Leave (setup saves progress first) |
| `?` | Show every key for this screen |
| `/` | Filter (Live) |
| `0` to `6` | Jump to a Live section; `0` is the overview |
| `r` | Retry the coordinator now (Live) |
| `c` | Copy the shown command |
| `d` | Show the exact edits (review step) |

## Slices

Each slice is one pull request with its own tests. Snapshot tests render
screens with ratatui's `TestBackend` at 58, 80 and 120 columns, with and
without `NO_COLOR`, and with an ASCII locale. Real-terminal behavior stays in
`tests/setup/guide.rs`.

| Slice | Files | Change | Check |
| --- | --- | --- | --- |
| 1. Frame and footer | `inline.rs`, `brand.rs` | Header rule with step label, dim key footer naming the Enter action, `›` pointer, `◉○` selection, glyph table with ASCII fallback | Snapshots at three widths, `NO_COLOR`, ASCII |
| 2. Collapse to receipts | `inline.rs`, `native.rs` | Replace the clear-on-exit with a one-line `✓` summary per step | Scrollback after a full run matches the "Done" wireframe |
| 3. Compact and monochrome mark | `brand.rs` | Full weave on first run only; one-line mark otherwise; single-ribbon outline under `NO_COLOR` | Snapshots for each row of the mark table |
| 4. Grouped review | `native.rs`, `plan.rs` | Per-agent groups, action words, purpose column, `d` for the diff, undo sentence | Plan with create, update and unchanged files renders as designed |
| 5. Live connect checklist | `native.rs`, `verify.rs` | Three-state checklist that ticks on receipts, timestamps, the exact command with `c` to copy | Existing receipt tests, plus a test that each receipt changes one row |
| 6. See a hold | `native.rs` | Offer `langspan demo` inline as the last step | The step prints the demo's refusal and holder |
| 7. Live rail and detail | `live.rs`, `dashboard/terminal.rs` | Typed fields on `Row` from the existing snapshot, section rail with counts, two-line rows, "Next" line and copyable command in details, teaching empty states, stale and down states, too-small message | Existing Live tests plus snapshots of every screen above at 100 and 60 |
| 8. Welcome and returning run | `native.rs` | Welcome with checkout and detected agents; returning screen with states | Snapshots for first and returning runs |

## Measuring it

Run the [native terminal review](https://github.com/Langspan/LangSpan.dev/blob/cc76ecdaf865a8d863ac21afc47f0c5c108ee401/docs/evidence/native-terminal/README.md) after
slice 5 and again after slice 8, with five developers new to the flow each
time. Record, per participant, the time from running `langspan` to the first
**Verified** state, and whether they can say what **Observed** means without a
hint. Bare `langspan` already opens the flow by the owner's decision; the
review can reverse that.

## Open questions for the owner

1. Should the welcome name the category ("the shipping layer for AI coding
   agents") or stay with the coordination purpose only?
2. Is copying with OSC 52 acceptable, given that some terminals ask for
   permission or ignore it?
3. Should step 4 (the example hold) be on by default, or offered only when
   no real hold has been seen yet in this checkout?
