# The live dashboard

**For:** developers and owners who want to watch what the coordinator knows, and
scripts that read its figures.
**Covers:** `langspan dashboard`: the Live, Value and Moments views, the demo,
`GET /api/events` and `GET /api/value`, the Replay view, GitHub data and the
browser check.
**Before you start:** a running coordinator
([start the coordinator](start-the-coordinator.md)).

## Watch from a terminal

Run `langspan` in a terminal to watch the local coordinator: what needs
you, each agent's work as it happens, the landing queue and the delivery
figures. It reads the coordinator directly and needs no browser. Use
`langspan status --json` for scripts. On a computer with no agent set up yet,
`langspan` runs the [setup guide](set-up-in-one-command.md#use-the-keyboard-driven-guide)
first. `langspan live` opens the terminal dashboard directly, set up or not.

| Section | Key | What it shows |
| --- | --- | --- |
| Overview | `0` | A line of figures (writes held in the last 10 minutes, files being edited, landings queued, sessions working and a sparkline of their steps), then what needs you first: **Not coordinated**, refusals, the queue, holds, agents and recent activity. |
| Refusals | `1` | Each refused write: the file, who was refused and who holds it. |
| Queue | `2` | Landings waiting for their turn on the integration branch, and how long. |
| Active holds | `3` | Files held for an edit not saved yet, by whom and for how long more. |
| Agents | `4` | Each session: its host, state, branch and task line. |
| Lanes | `5` | Each session's recent work on one row of time, as the web [Live view](#live) draws it (below). |
| Workspaces | `6` | Each checkout and its branch. |
| Activity | `7` | The newest 120 events in words, newest first, with their age. |
| Value | `8` | The dashboard's [Value view](#value) for the repository you started it in (below). |

**Not coordinated** opens the Overview while there is a problem, with a `⚠`
in the header: an agent host on this machine without LangSpan hooks, with
the command that previews its install; a checkout whose hooks were turned
away, with the `langspan workspace move` command that fixes it; or a
workspace whose scan failed. `y` copies the command.

**Lanes** gives each session one row, named by its branch or checkout, never
its task line; sessions on one branch also carry their session, as the
other sections name it. Each step is a mark: `●` edited, `○` read, `▪` ran a
command, `▲` write held, `✓` saved, `↗` and `↘` a message sent and received.
A line joins one session's steps, dotted after a pause of more than 30
seconds. A held write draws `┆` through the lanes up to the session that
held the file, marked `◆`. The selected lane's steps are listed below in
words, newest first: "Write held", "Read again", "Saved after re-reading".
The view shows the last 30 seconds, or 1, 2, 5, 15 or 60 minutes, the
shortest that holds the work, until `+` or `-` chooses.

**Value** has the same sections, charts and tables as the web view. It shows
what each release delivered and the work waiting for one, DORA's four keys
with a chart of each day against its target, the work mix against its
target, the backlog, what LangSpan did between agents and the landing queue.
Each chart says its least-squares trend in words. Tables, the charts by
four-hour window and how each figure is measured stay folded until you press
`t`; `[` and `]` move between sections. The figures are read when you open
the section, again every minute while it is open, and when you press `r`.
While the terminal dashboard runs, its log lines go to `live.log` in the state directory
instead of the screen.

| Key | Does |
| --- | --- |
| `Tab`, `←` `→`, `0`–`8` | Change section. |
| `↑` `↓` or `j` `k`, `PgUp` `PgDn`, `g` `G` | Select a row or lane. |
| `Enter` | Inspect it: when it happened, and what the coordinator knows about its file (holds, the agents who touched it, interface notices, refused edits, and messages and notes about it). Wide screens show the inspector beside the list. |
| `y`, `Y` | Copy the selection's path, session or fix command, or everything the inspector shows, to the clipboard through the terminal (OSC 52; tmux needs `set-clipboard on`). |
| `:` or `Ctrl-P` | Find any section, row, lane or action by typing a few of its letters. |
| `/` | Filter the list as you type; `Esc` clears it. |
| `p` or `Space` | Pause updates to read; again to catch up. The header counts the updates waiting. |
| `?` | Show every key. `S` then opens setup and `W` the web dashboard. |
| `q` or `Ctrl-C` | Quit. |

The mouse works too: click a section, a row or a key at the bottom, click a
selected row again to inspect it, and scroll with the wheel. `m` turns the
mouse off so you can select text with a drag; most terminals also select
while you hold Shift (Option in macOS Terminal and iTerm2).

A new refusal or setup problem shows as a notice in the top right for six
seconds and marks its section `•` until you open it; `Esc` dismisses
notices. The window title counts the problems, the writes held in the last
10 minutes and the sessions working, so a tab shows them while the window is
behind others. When the coordinator stops answering, the header says since
when and the lists dim until it answers again.

Before the coordinator first answers, and while the Overview has nothing
to show (no agents and nothing needing you), it opens on a home screen:
Ember, a deep-red pixel ant with dim antenna tips, and the word **Resting**.
At 40 columns the word sits below Ember. In the swarm control pane, Ember
appears beside the lanes when space permits. The antenna tips turn amber for
**Swarm forming** and teal for **Working**. When a task moves to done, Ember
hops and briefly shows **Shipped** in teal. **Waiting on you** shows amber
tips and a raised sign. Ember stays still until the wait ends. Press `w` to
reach the waiting member. With `NO_COLOR=1` or `LANGSPAN_NO_ANIMATION=1`,
Ember stays still and the word identifies the state.

Where the terminal shows 256 or more colours, the section list, the Now
line, the inspector and anything opened over the screen are filled
surfaces instead of boxes; the pane the keys move in has a warmer border;
the selected row has a quiet background; and a lane with a step in the
last 15 seconds has a soft sweep across its name. Colours follow what the terminal says it can show: `NO_COLOR` or
`TERM=dumb` turns them off, `COLORTERM=truecolor` draws the brand colours,
and 16-colour terminals keep their own theme's colours. Every colour comes
with a mark or a word, so nothing depends on colour alone. Set
`LANGSPAN_NO_ANIMATION` to stop changed rows flashing.

## Open the dashboard

`langspan dashboard` serves LangSpan Live, a read-only page of what this
coordinator knows, on `127.0.0.1:7311`. It prints a URL with a token for this
run. With `--open`, the browser receives a private redirect file. The dashboard
removes it when it receives that launch’s authenticated page request. If no
request arrives within 30 seconds, it removes the file and prints a warning.
You can still open the printed URL.

```sh
langspan dashboard --open
```

```mermaid
flowchart LR
    Cmd["langspan dashboard"] -->|"prints URL with token"| Browser["Browser page"]
    Browser -->|"GET /api/state, /api/events every 2 s"| Dash["Dashboard on 127.0.0.1:7311"]
    Browser -->|"GET /api/value once a minute, Value view"| Dash
    Dash -->|"reads"| Daemon["Coordinator"]
```

*Figure 1. The page polls the dashboard, which reads the coordinator; the token
in the printed URL authorizes each request.*

The page polls `GET /api/state` and `GET /api/events` every two seconds and has
three views, switched by the Live, Value and Moments buttons under the header.
Live opens first. The view is kept in the URL as `#live`, `#value` or
`#moments`, so a link opens it; an old `#files` link opens Live.

If the coordinator stops answering, the page keeps the last view, dims it and
says since when. The page follows the system's light or dark theme; the theme
button switches it.

## Open from a phone home screen

To open the dashboard from a phone through a private VPN reverse proxy (such as
Tailscale Serve, Caddy or nginx on the same machine), keep the listener on
loopback (`127.0.0.1:7311`), allow the proxy's exact hostname, and keep the
token in an owner-only (`0600`) file so a saved shortcut survives restarts:

```sh
langspan dashboard \
  --allow-host mac.tailnet.example \
  --token-file ~/.local/state/langspan/dashboard.token
```

- `--allow-host HOST` accepts that exact `Host` header (case-insensitive
  hostname with an optional `:PORT`; pass the flag more than once for multiple
  names) while rejecting other hosts with `421`.
- `--token-file FILE` reads an existing 64-character hexadecimal token from an
  owner-only (`0600`) regular file, or creates one atomically on first run.
  LangSpan refuses symlinks, group- or world-readable files, and malformed
  tokens.
- The dashboard serves `/manifest.webmanifest`, `/icon.svg`, `/icon-512.png`
  and `/apple-touch-icon.png` from its embedded LangSpan brand kit with no
  token in any manifest field or icon URL.
- Open the printed URL over your private proxy once, then add the page to your
  phone's home screen. The page saves the token in same-origin `localStorage`
  after the server accepts it, and prompts for the token once if a standalone
  home-screen app launches `/` with isolated storage. Every `/api/*` endpoint
  still requires the token.

## Moments

**Moments** replays the scenes in the events the Live view already read. The
view makes no request of its own.

| Scene | What it shows |
| --- | --- |
| Briefings | A briefing delivered. |
| Held writes | A held write answered by an edit. |
| Changes heard | A change another session was told about. |
| Writes kept apart | Writes the coordinator kept apart. |
| Messages | Messages between sessions. |
| Landings | The branch, the landed commit and the commits it took in. |
| Held renames | Each file, the old name and the new name, or "removed". A rename hold the feed doesn't name makes no scene. |

Each scene names its sessions, paths and the event numbers it came from, and
time with no activity is cut to a minute. Left and Right move between scenes.

Below the tour, the Scoreboard counts those events and names each count's
source (the event log, or GitHub through `gh`). A figure nothing measures yet,
such as merge conflicts, reads "Not measured", never 0.

## Live

**Live** shows recorded work as it happens, in the homepage hero's design. Each
local session is a lane, named by its branch or else its workspace, with its
harness beneath; a session that has ended takes its workspace's branch, and
sessions on one branch are numbered, such as "feat/billing (2)". A lane never
shows the session's prompt or task line. Paths Git ignores, such as build
output under `target/`, are left out, as everywhere else in LangSpan.

```mermaid
flowchart LR
    Change["Edit by one agent"] -->|"coral wire, Held"| Held["Write held card of another agent"]
    Held -->|"line, dashed after 30 s"| Next["That agent's next card"]
```

*Figure 2. The only wire between lanes runs from the change that caused a held
write to the held card; lines inside a lane join one agent's cards.*

The title bar counts the agents active now. Each card is one recorded step in
words: "Read", "Edited", "Ran a command", "Write held" with the reason, and
"Saved after re-reading" or "Saved on retry". Edits of one file, or reads, in a
row within 20 s share a card with a count, such as "3 edits".

| Element | Meaning |
| --- | --- |
| Line between an agent's cards | Joins each card to the agent's next, dashed after a pause of more than 30 s. |
| Coral wire labelled "Held" | Runs from the change that caused a held write to the held card; nothing else draws a wire, and work on another machine never does. |
| Active agent | One with a recorded tool step or lease in the last 10 minutes (a session that only started doesn't count). |
| Line above the lanes | Counts the writes held in the same 10 minutes. |

### Controls

| Control | Behavior |
| --- | --- |
| **Pause** | Stops the motion until you press **Play**. Other interactions don't resume it. |
| **Follow newest** | New work enters from the right while it is on. Any other interaction pauses it, and it resumes after 8 seconds, or once a card's details close. |
| **+**, **−**, **Fit** | Zoom, and show all the work; dragging or pinching pans and zooms. |
| Keys, canvas focused | Arrow keys pan, `+` and `-` zoom, `0` fits, `L` follows the newest work. |
| Lanes | At most 6 show at once (3 on a phone). With more agents, the canvas opens on the lanes with the most work in view at the newest step, and keeps to them as work arrives until you scroll; once it has focus, the wheel scrolls through the lanes, and **Follow newest** scrolls back. Ctrl or Cmd with the wheel zooms. |
| Click a card, a wire's label or a lane name | Opens its recorded details: the file, the time, why a write was held (the refusal LangSpan recorded, such as "another agent is editing it"), the other agent, and what the held agent did next. Details never open on their own. |
| **More about this file** | Collapsed, at the end of a card's details: the sessions that touched the file in its repository, its holds and refused edits, an interface notice on it and the messages and notes about it, as the coordinator reports them now. |
| Reduced motion, or `?motion=static` in the URL | The view shows the newest work without motion. |

The view keeps the newest 4,000 feed rows. On opening it reads only the log's
tail: it finds the newest step, then reads back to the 10 minutes of recorded
work before it (at most 4,000 rows), so a long log draws at once and shows its
current work, not its oldest. Steps without a recorded time (a session starting,
a lease) are never cards; a lane's details list them.

### Not coordinated

**Not coordinated**, under the Live canvas, shows only while there is a
problem: the install command for each agent host without LangSpan hooks, and a
**Hooks turned away** card for a checkout whose hooks the coordinator turned
away in the last 30 minutes (issue #714).

```mermaid
flowchart LR
    Hook["Hook from a checkout"] -->|"workspace ID registered at another root"| Daemon["Coordinator"]
    Daemon -->|"turns it away, keeps last 4 in memory"| Card["Hooks turned away card"]
    Card -->|"gives"| Move["langspan workspace move ID NEW_ROOT"]
```

*Figure 3. A checkout whose hooks name an ID registered elsewhere is turned
away and shown on the card with the command that rebinds the ID.*

Its hooks name a workspace ID that is registered at another root, often a
checkout this one replaced. No session there is registered, so none is counted,
briefed or admitted, and the Active sessions count says so. The card names both
roots and gives the `langspan workspace move` command that rebinds the ID; for
a checkout that is not a replacement, reinstall its hooks with an ID of its own.

The daemon keeps the last 4 such checkouts in memory, not in its log. The Value
view's Coordination section names the same checkouts, since its figures leave
their sessions out (issue #726). A checkout that replaced a deleted linked
worktree of the same repository is not turned away: its first hook moves the
workspace to it.

## Value

**Value** draws `GET /api/value` (below), read once a minute while the view
shows ([ADR 0045](../adr/0045-dashboard-value-view.md)). From top to bottom
(issue #743):

| Section | What it shows |
| --- | --- |
| 1. **Value delivered** | The features and fixes the last 24 hours' releases delivered, beside the 24 hours before; the features and fixes landed but in no release yet, and how long the oldest of them has waited; and each release of the 7 days, newest first, as a bar of its features and fixes under a hatched bar of the waiting work. "Every release" adds enablers. |
| 2. **Delivery performance** | DORA's four keys over the 7 days: deployment frequency, lead time from landing to release, change failure rate and time to restore, each with its band (elite, high, medium or low) and a line of its 7 days; then a small chart of each by day, the batch size (landings per promotion), and every day's numbers. |
| 3. **Work mix** | The landings of the last 24 hours and 7 days by kind (features, bugs, enablers, no type) as one bar each, with the target's two marks, from `.langspan/work-mix.json` or the default of 70, 20 and 10; then the numbers, and the landings by Conventional Commits type; then the sessions working now against the file's limit per area, by the area of the issue each one's prompt names (with GitHub data on). |
| 4. **Backlog** | Open issues by type, and the ten open ones the repository ranks highest by WSJF, by issue number (with GitHub data on). |
| 5. **Coordination** | What LangSpan did between agents, then the landing queue: the landings waiting for the integration branch to turn green and how long, and how each queued landing that ran ended and how long it waited. |

Then how these are measured, collapsed.

| Drawing rule | Detail |
| --- | --- |
| Change from before | Each of the last 24 hours' release counts shows its change from the 24 hours before: an arrow for the direction, green when better, red when worse and gray where there is no better direction. |
| Trend | Each chart has a dotted least-squares trend over its closed days or windows (at least 3) and, where one is set, its target. |
| Tables | Each section has a table of its numbers. |
| Change failure rate | A bar is red only above its target. |
| Width | Each chart is drawn at the width it is shown at, so its labels are 11 px on every screen, and drawn again when that width changes. |
| States | A region shows a skeleton while loading, "No value yet" while empty, and the reason with **Read it again** when its source can't be read. |
| GitHub off | Its figures keep their place with a dash or a gray chart and a **Connect GitHub** link; the button opens three steps to copy: install `gh`, `gh auth login`, and the command that turns GitHub data on. |

## The demo

`langspan dashboard --demo` serves the same page with four fictional scenes,
labeled "Simulated data", for demonstrations, in the Files panels the live page
used to show as a view of their own. They have four parts:

| Part | What it shows |
| --- | --- |
| **Counts** | Active sessions (the coordinator's count on every machine), shared paths, held files, refusals, interface notices, checks and landings. Each count adds the rows shown to the rows the view left out. Refusals are searched in the newest 5,000 recorded events and receipts; a `+` after the count means more exist than are listed, so the number is a lower bound. "How the counts are made", under the panels, defines each one. |
| **Traffic scope** | Sessions in rows, grouped by workspace on this machine and by teammate, and file paths in columns. A column is one path in one repository, so linked worktrees share it and an unrelated repository's file of the same name does not. A session row names its harness and short session ID, then its branch, or else its workspace (a teammate's machine), never its prompt or task line. Each cell names its signal in text: refused, held, teammate editing, shared, interface notice, teammate published or recent. By default the matrix shows only paths with a coordination signal and sessions current in this run; the filters show every observed path, every listed session, this machine or teammates, and narrow paths by text. At most 40 path columns are drawn, with a count of the rest. |
| **Coordination evidence** | Refusals, interface notices, checks, landings, push turns, messages and notes, newest first where a time was recorded and with a dash where none was. It is the current view, not an event log. Its footer carries this month's refusal count (see [refusals this month](refusals-this-month.md)). |
| **Inspector** | Select a path, a cell, a session or a record to see its evidence: who touched it, holds, refusals, the interface change and the files that name it, messages about it, and the limits of each record. |

Selection, keyboard focus and scroll position survive each new scene. The demo
reads nothing from the coordinator, and its `/api/state` and `/api/events`
answer 404. The live page never contains the demo scenes.

## The API

Both endpoints need the token from the printed URL and the dashboard's `Host`
([ADR 0013](../adr/0013-dashboard.md)).

| Endpoint | Serves |
| --- | --- |
| `GET /api/events?after=SEQ&limit=N` | The coordinator's event log in seq order, for the Live view or a script. |
| `GET /api/value` | The figures of the Value view, version 1. |

### Events

`after` defaults to 0, `limit` to 100 (at most 1000), and the next poll asks
after the reply's `next`. A page can hold fewer rows than asked; read until one
comes back empty. Each row carries only the event's seq, type, session,
workspace, time and file paths, never prompt summaries or message text, and
leaves out the paths Git ignores in the row's workspace. Version 2 adds, where
the event records them, a refusal's `peer_session_id` and `refusal` kind, an
operation's `tool` and `result`, a read or write's `origin`, and a clock
anchor's `wall_ms` and `clock_ms`.

### Value figures

`GET /api/value` counts 4-hour windows aligned to UTC over the last seven days,
and the last and previous 24 hours (the newest six windows and the six before
them). Each of its sections names its source and its `state`, so a source that
can't be read says why and the others still answer.

```mermaid
flowchart LR
    Log["Event log"] -->|"coordination"| Value["GET /api/value"]
    Git["Git at --root"] -->|"delivery, queue"| Value
    Transcripts["Claude Code transcripts"] -->|"tokens"| Value
    Gh["GitHub through gh, off by default"] -->|"github, wip areas"| Value
    Value -->|"each section names its source and state"| Reader["Page or script"]
```

*Figure 4. Each section of the answer comes from one source and says whether
that source could be read.*

| Section | Content |
| --- | --- |
| `coordination` | From the coordinator's event log: refused writes and how many the same session later completed (it was granted a lease on one of the refused paths), interface notices and those with dependents, briefings, messages, and agents working at once. Each event is placed on the wall clock through the newest `clock_anchored` row before it, as the Live view places it; events before the first anchor count as `undated`. |
| `delivery` | From Git in the repository at `--root` (default: the current directory), the first-parent commits of `--onto` (default: the branch `origin/HEAD` names) as merged changes, its tags as releases, and lead time from a change's landing to the first tag that contains it (issue #743). Details below. |
| `wip` | The sessions working now (a tool step in the last 10 minutes) and how many of them name no issue, then, with GitHub data on, `areas`: for each `area:` label of the issues their latest prompts name, its sessions, its issue numbers, and `over` when the sessions pass `per_area`. Sessions on an issue with no area label, or one GitHub didn't list, are in `no_area`. `classes` counts the sessions by their issue's kind: a `type: story` is a feature, `type: enabler` an enabler, `bug` or `type: bug` a bug, and anything else `unclassified`. Only the issue number is kept from a prompt; area label names are shown as text, at most 80 characters. |
| `queue` | The landings `land` queued while the integration branch was red (issue #814), read from the state directory's `land-queue/`. `waiting` has each one still waiting, oldest first, with its commit count and how long it has waited; `ran` has each one that ran in the seven days, newest first (at most 50), with how long it waited and its result (`landed`, `conflict`, a gate failure, or `not_run`). The last and previous 24 hours count those that ran, those that landed, and the median and longest wait. |
| `tokens` | Tokens and tokens per change, counted from the Claude Code transcripts as [`langspan tokens`](tokens-per-merged-change.md) counts them, with the uncached input, cache reads and output per change apart. |
| `github` | Change failure rate, recovery time, the backlog and pull request flow, from GitHub through your own `gh` sign-in. It is off until you turn it on ([GitHub data](#github-data)). |

#### The `delivery` section

| Field | Content |
| --- | --- |
| `delivery.releases` | For each release, the changes it was the first to contain by class. |
| `delivery.waiting` | The changes no release contains yet, how many of them are on `--onto`, and when the oldest landed. |
| `delivery.dora` | Each of the last seven days' figures, the week's (`last_7d`) and its DORA band (`bands`: releases elite at seven a week and high at one; lead time elite under 24 hours, high under a week and medium under 30 days), and `batch`, the median landings per promotion. |
| `delivery.mix` | Each window counts the landings by class in `classes`: `feat` is a feature, `fix` a bug fix, `test`, `docs`, `refactor`, `chore` and `ci` are enablers, and a change of any other type, or none, is `unclassified`. |
| `delivery.promotions` | Each promotion of the last seven days with its batch, the landings it was the first to carry (when a landing branch is named, below). |
| `delivery.policy` | The work mix the repository aims for, read from `.langspan/work-mix.json` as committed on that branch (issue #741), such as `{"version": 1, "mix": {"feature": 70, "bug": 20, "enabler": 10}}`; the shares are percent and add up to 100, and any other key or version is refused with what is wrong. Version 2 adds `"wip": {"per_area": N}`, the most sessions working in one area at once, from 1 to 64, given as `per_area`. Its `state` is `none`, with the default of 70, 20 and 10 and how to declare one, when the branch has no such file. |

When changes land on another branch first and reach `--onto` as squashes, name
it with `git config langspan.dashboardLanded origin/trunk` (read at each
request). Its first-parent commits are then the changes (a merge of `--onto`
back into it is none), `landed_on` names it, and a landing is released by the
first tag of an `--onto` commit whose tree is the landing's or a newer
landing's, as a squash's is. That first `--onto` commit promotes it.

#### The `github` section

| Field | Content |
| --- | --- |
| `github.dora` | The seven days of change failure rate and recovery time with the week's bands (failure rate elite to 5%, high to 10% and medium to 15%; recovery elite under an hour, high under a day and medium under a week). |
| `github.open_by_type` | Open issues by their `type: story`, `type: bug`, `type: enabler` or `type: epic` label (a `bug` label counts as a bug), and the rest as `untyped`. |
| `github.ranking` | The ten open issues with the highest weighted shortest job first (WSJF) from `.langspan/wsjf.json` on the landing branch, such as `{"version": 1, "ranked": [{"issue": 12, "value": 8, "time": 5, "risk": 3, "size": 2}]}`: WSJF is the value, time criticality and risk reduction added up and divided by the size, to one decimal. Its `state` is `none`, with how to declare one, when the branch has no such file. |

The answer lists its confounders. The same log, history, transcripts, GitHub
answers and time give the same answer; `fixtures/value-v1.json` pins its shape.
No figure is judged by a model.

### Read it without the page

Send the token from the printed URL (the value after `?t=`) in the
`X-LangSpan-Token` header:

```sh
curl -s -H "X-LangSpan-Token: TOKEN" http://127.0.0.1:7398/api/value
```

The following response comes from langspan 0.16.2 serving `langspan dashboard
--root REPO --listen 127.0.0.1:7398` for a temporary repository: two commits on
`origin/main`, the tag `v0.1.0` and one refused write. It is shortened: the
per-window arrays, `previous_24h`, `mix`, `dora`, `promotions`, `policy`,
`confounders` and some `source` and `detail` fields are left out, and the
temporary paths are shown as `REPO` and `HOME`. With no Claude Code transcripts
in that home, `tokens` says why it failed, and the other sections still answer:

```json
{"version": 1, "asof": "2026-11-29T19:30Z", "window_hours": 4,
 "coordination": {"source": "the coordinator's event log", "state": "ok", "last_24h": {"refused": 1, "settled": 1, "iface": 0, "iface_all": 0, "briefings": 1, "messages": 0, "agents": 2, "conc": 0.0}, "events": 43, "complete": true, "undated": 0, "refusal_kinds": {"stale_base": 1}},
 "delivery": {"state": "ok", "releases": [{"feature": 1, "bug": 0, "enabler": 1, "unclassified": 0, "total": 2, "tag": "v0.1.0", "t": "2026-11-29T19:30Z"}], "waiting": {"feature": 0, "bug": 0, "enabler": 0, "unclassified": 0, "total": 0, "promoted": 0, "oldest": null}, "landed_on": null},
 "tokens": {"source": "Claude Code transcripts", "state": "failed", "error": "no Claude Code transcripts at HOME/.claude/projects: set CLAUDE_CONFIG_DIR to the folder Claude Code signs in with"},
 "github": {"source": "GitHub, read through gh", "state": "off", "detail": "GitHub data is off. To read change failure rate, recovery time, the backlog and flow through your own gh sign-in, run git -C REPO config langspan.dashboardGithub true", "command": "git -C REPO config langspan.dashboardGithub true"},
 "wip": {"per_area": null, "working": 2, "no_issue": 2, "state": "no_github"}}
```

### Replay

`langspan dashboard --replay DIR` adds a Replay view: two recorded benchmark
runs of one task side by side, one in the `worktrees` arm and one in the
`langspan` arm. `DIR` is a benchmark `--output` directory, or a directory of
such runs, each with a `record.json`. The dashboard takes the newest run of each
arm, preferring two of the same family, seed and session count.

| Aspect | Detail |
| --- | --- |
| Each column | The run's date, host, model and number of runs, where LangSpan held a write, a timeline, and the oracle's three figures: stale-name writes admitted, whether the combined build passed, and the time to fix the last caller. |
| No numbers | A dry run, a stand-in agent or a run that did not finish shows why it has no numbers, never a zero. |
| Without `--replay` | The view is not offered and `GET /api/replay` answers 404. |
| Access | GET only, behind the token; a record's text is drawn as text. |
| Evidence | No run record from a real Claude Code run is retained yet, so the tests use records they write themselves. |

### GitHub data

GitHub data is off by default, and nothing is sent over the network while it is
off. To turn it on for the repository at `--root`, run:

```sh
git config langspan.dashboardGithub true
```

```mermaid
flowchart LR
    Setting["git config langspan.dashboardGithub"] -->|"read at each request"| Dash["Dashboard"]
    Dash -->|"gh auth status, then read-only gh api --method GET"| Gh["gh, your own sign-in"]
    Gh -->|"CI runs, issues, closed pull requests"| Dash
    Dash -->|"kept 10 minutes, a failure 1 minute"| Value["github section"]
```

*Figure 5. With the setting on, the dashboard asks `gh` read-only questions and
keeps each reading for a while; `gh` holds the credential.*

The setting is read from Git's configuration at each request, so it takes
effect at the next reload; `git config --unset langspan.dashboardGithub` turns
it off again. The dashboard then runs the GitHub CLI, `gh`, from its `PATH`,
never through a shell, as `gh auth status --hostname github.com` (its exit code
is the only part read) and as read-only `gh api --method GET` calls. It asks
for the repository the `origin` remote names: main's completed CI runs, the
issues changed in the last seven days and every open issue, and the closed pull
requests. `gh` keeps your sign-in; LangSpan never reads, stores or prints a
credential.

`github.state` says where it stands, with `command`, the exact command that
turns it on:

| `state` | Meaning | What to do |
| --- | --- | --- |
| `no_cli` | `gh` is not on the dashboard's `PATH`. | Install it from <https://cli.github.com>. |
| `off` | `gh` is installed and the setting is unset or `false`. `gh` is not run. | Run `command`. |
| `signed_out` | The setting is on and `gh auth status` failed. | Run `gh auth login`, then reload. |
| `on` | The figures follow. | Nothing. |
| `error` | The setting is not `true` or `false`, the origin is not on GitHub, or a `gh` call failed, ran out of time or answered something else; `error` says which. No figures are shown. | Fix what `error` names, then reload. |

When on, the section has the same windows and days as the others:

| Figure | Detail |
| --- | --- |
| CI | Main's completed and failed runs. |
| Change failure rate | In percent: failed main runs over completed ones, of every workflow. |
| Recovery time | The median in minutes, from the first failed run of a red streak finishing to the next successful run finishing. |
| Pull requests | Merged pull requests by `feat` and `fix`, and their median cycle time from opening to merge. |
| Issues | Filed, bugs filed, closed, open, and open `review follow-up` issues. |
| Backlog burn-up | Issues filed and closed since the first window, and open, at each hour, and every 6 hours those filed by kind. A kind comes from fixed label names and fixed words in the title; titles, bodies and logins are never kept or served. |
| `dropped`, `truncated` | `dropped` counts items GitHub answered in another shape; `truncated` says a kind had more than 1,000 items and the oldest were not read. |

| Bound | Value |
| --- | --- |
| Each `gh` call | 20 seconds and 8 MiB of output. |
| One reading | 60 seconds. |
| A reading is kept | 10 minutes; a failure or a missing sign-in, 1 minute, before `gh` is asked again. |
| Logging | Each call's endpoint, exit code and duration go to stderr, never its answer. |

## The browser check

`scripts/dashboard-browser-check.mjs` drives the real binary and a headless
browser that speaks the DevTools protocol (`--browser PATH`; Node 22 or later,
no packages) at 390, 820, 1024, 1280 and 1680 px in both themes. It checks
hostile text, polling, refused tokens, the stale view, selection and focus
across refreshes, page-level overflow, requests beyond the page's origin and
accessibility rules, and saves screenshots under `target/dashboard-browser`.
`--axe PATH` also runs axe-core; `--state-dir DIR` only reads an existing
coordinator.

## Check that it worked

`langspan dashboard --open` opens the Live view with the token in its URL, and
`curl` with the `X-LangSpan-Token` header returns JSON from `/api/value`.

## Next steps

- [The day so far](the-day-so-far.md)
- [The coordination report](the-coordination-report.md)
- [Move, switch and remove a workspace](move-switch-and-remove-a-workspace.md)
