# The live dashboard

**For:** developers and owners who want to watch what the coordinator knows, and
scripts that read its figures.
**Covers:** `langspan` / `langspan live` in a terminal, headless JSON streams
(`langspan status --json`, `langspan watch --ndjson`, MCP `langspan_events`),
and the retirement of the browser HTTP dashboard.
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

Where the terminal shows 256 or more colors, the section list, the Now
line, the inspector and anything opened over the screen are filled
surfaces instead of boxes; the pane the keys move in has a warmer border;
the selected row has a quiet background; and a lane with a step in the
last 15 seconds has a soft sweep across its name. Colors follow what the terminal says it can show: `NO_COLOR` or
`TERM=dumb` turns them off, `COLORTERM=truecolor` draws the brand colors,
and 16-color terminals keep their own theme's colors. Every color comes
with a mark or a word, so nothing depends on color alone. Set
`LANGSPAN_NO_ANIMATION` to stop changed rows flashing.

## Browser dashboard retired

The loopback HTTP server and browser dashboard (`/` and `/api/state`,
`/api/events`, `/api/value`, `/api/replay`) are retired. `langspan dashboard`
prints a pointer to `langspan` and exits 0 without opening a listener.

Use these surfaces instead:

- Terminal: `langspan` (or `langspan live`) to watch sessions, holds, lanes,
  activity and swarms.
- Scripts and tools: `langspan status --json` for a snapshot, `langspan watch --ndjson`
  for a newline-delimited stream of persisted events, `langspan events --json`
  for paged raw events, and MCP `langspan_events` for agents.

### Live

Use the terminal **Lanes** view (`5` in `langspan live`) instead of the retired
browser Live canvas.

### Value

The HTTP `/api/value` endpoint and browser Value view are retired. Delivery and
coordination metrics are computed from the coordinator's event log, Git history
and transcripts (see [the Value view concept](../concepts/value-view.md)).

### Replay

The browser `/api/replay` view is retired. Raw benchmark records remain under
the benchmark output directory, and `langspan replay --at` reconstructs
coordinator state from the CLI.

### GitHub data

GitHub data is off by default, and nothing is sent over the network while it is
off. To turn it on for a repository, run:

```sh
git config langspan.dashboardGithub true
```

`git config --unset langspan.dashboardGithub` turns it off again. When on,
LangSpan runs the GitHub CLI, `gh`, from `PATH` with read-only
`gh api --method GET` calls and keeps your `gh` sign-in untouched.

## Check that it worked

Run `langspan status --json` or `langspan watch --ndjson --max-lines 1` against
a running coordinator to confirm JSON and event streaming work without an HTTP
server.

## Next steps

- [The day so far](the-day-so-far.md)
- [The coordination report](the-coordination-report.md)
- [Move, switch and remove a workspace](move-switch-and-remove-a-workspace.md)
