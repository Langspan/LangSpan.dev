# ADR 0045: The dashboard's Value view and its data sources

**Status:** Owner decision, 28 November 2026
([issue #658](https://github.com/Langspan/LangSpan.dev/issues/658) and its
comment). Planned: the shell is
[issue #668](https://github.com/Langspan/LangSpan.dev/issues/668), the local
data [issue #669](https://github.com/Langspan/LangSpan.dev/issues/669) and the
GitHub data [issue #670](https://github.com/Langspan/LangSpan.dev/issues/670).
It extends [ADR 0013](0013-dashboard.md) and keeps every boundary that ADR
sets: loopback by default, a token per run, read-only routes and a page that
places values as text.

**Amended 4 December 2026.** Value view has shipped. The terminal and browser
render the same projection, and each source reports its own state. Review both
surfaces with the same inputs and time. Identify the source of each figure in the
rendered result. Revisit if the two views disagree or a figure lacks a source.
[Value view](../feature-map.md#value-view)

## Context

The dashboard shows what agents are doing now. Nothing in it says whether
LangSpan pays for itself on the work it coordinates: whether changes merge
faster or break main less, what they cost in tokens, and what the coordinator
did along the way. The owner reviewed a working prototype of such a view and
approved it. The [mission](../mission.md#what-success-means) separates
receipt, response and outcome; the view has to keep them apart and must not
present a trend as proof that LangSpan caused it.

Three inputs need decisions. Delivery, backlog and flow figures live on
GitHub, and the dashboard is local. Coordinator events carry the daemon's
monotonic time, not a wall time. No source records each time a person steps
in on a change.

## Decision

**Two views: Live and Value.** Live is the landing view. The Files view's tab
goes; its per-file facts (sessions that touched the path, holds, refused
edits, interface notices, messages) move into a Live card's details popover
as a collapsed "More about this file" section, which reuses the inspector's
facts for that path. Coordinator health goes (owner's design pass, 29
November, issue #730): under the Live canvas, shown only with Live and only
while there is a problem, a "Not coordinated" section keeps the install
command for each agent host without hooks and the "Hooks turned away" card
of issue #714, since nothing else shows them. The URL names the view (`#live`,
`#value`); an old `#files` link lands on Live.

**Value is ordered around delivery to customers, value first.** Its title
is "Value delivery". Top to bottom, in the order of the owner's approved
reference of 29 November
([issue #743](https://github.com/Langspan/LangSpan.dev/issues/743)), which
replaced the headline strip, the burn-up backlog, Cost and Flow of the
earlier pass (issue #730):

1. Value delivered: the features and fixes each release was the first to
   contain, the work landed but in no release yet and the age of the
   oldest of it, and each release of the 7 days beside the waiting work.
2. Delivery performance: the four keys of DevOps Research and Assessment
   (DORA) over the last 7 days (deployment frequency, lead time from
   landing to release, change failure rate and time to restore), each with
   its band at the reference's levels and a line of its days, then one row
   of small charts by day, each beside its **Target**, the elite level
   (lead time 24 hours, change failure rate 5 %, restore 60 minutes), and
   batch size as a supporting line. These levels were not checked against
   the DORA report again for this record. A change failure rate bar is
   neutral, and red only above the target.
3. Work mix: landed changes by Conventional Commits class against the
   repository's `.langspan/work-mix.json` (issue #741), or 70 % features,
   20 % bugs and 10 % enablers, over 24 hours and 7 days.
4. Backlog: open issues by their `type:` label, and the open issues with
   the highest weighted shortest job first (WSJF) in the repository's
   `.langspan/wsjf.json`, by number; titles and links stay off the page,
   which holds no address beyond its own origin.
5. Coordination, what LangSpan did between agents: overlaps settled by
   agents, interface notices that reached dependents, agents working at
   once, and merged changes per agent, as numbers, with their charts under a
   disclosure. Above them, while the coordinator has turned hooks away in
   the last 30 minutes, a line names each such checkout, its workspace and
   the registered root, since those sessions are in none of the figures
   (issue #726). It comes from the Live view's last answer
   (`refused_roots`), which the coordinator keeps in memory only.
6. How these are measured, collapsed: the rules and the confounders.

Token use stays in `/api/value` and `langspan tokens`; the page no longer
draws it. Stat labels, section titles and source tags carry no icon (a
DORA band carries one beside its word), and every chart is drawn at the
width it is shown at.

The claims table of the first prototype is dropped. The view uses the
dashboard's own tokens and parts (KPI strip, panels, facts, the explain
disclosure), at most three series per chart told apart by lightness, every
value also in a table (nothing only on hover), and four states per data
region: loading, empty, error and full.

**Measured arrows and trend lines, not judged readings.** Each headline
figure and tile shows its change from the 24 hours before: an arrow for the
direction, green when better and red when worse, and grey when the figure has
no better direction (agents working at once). The arrow, the sign and an
accessible label carry the meaning, so color is never the only cue. Every
chart draws a dotted least-squares line over its closed windows (at least 3,
a partial window left out) beside its target. Nothing on the page is judged
by a model, and no text says a figure is good or bad beyond the arrow's fixed
rule.

**One read-only `GET /api/value`, computed deterministically.** The dashboard
server answers it behind the same token, `Host` check and policy as
`/api/state`. The same coordinator log, Git history, transcripts, GitHub
answers and as-of time give the same JSON. Windows are 4 hours, aligned to
UTC; "last 24 hours" is the newest 6 windows, and the newest window is marked
partial. The computation is a pure module with its inputs and clock
injected; adapters read each source. Each figure names its source and its
confounders. The answer is versioned, with a golden page in `fixtures/`, and
each source reports its own state (`ok`, `off` or `failed`, with the reason)
so one failing source never blanks the others. Issue #669 pins the fields.

- **Coordinator log**, read through the socket's existing read-only commands
  (`Command::Events`), never by opening the database. An event's time is its
  daemon time placed on the wall clock through its own generation's
  `clock_anchored` event, as the Live view does. An event recorded without a
  time is never placed in a window or given an estimated one. A refused write
  counts as settled when the same session is later (by seq) granted a lease
  on one of its refused paths; settlement is decided by order, not time. An
  interface notice counts when it names at least one dependent. Agents
  working at once come from the same log (issue #669): a session counts as
  working for the Live view's 10 minutes after each timed tool step (a read,
  an operation or a refused write), and the figure is the time-weighted mean
  of working sessions in a window.
- **Git**, through the dashboard's existing Git runner, read-only: merged
  changes are main's first-parent commits; a release is a tag on that
  history; lead time is the median, over the changes a tag released, of the
  tag's time minus the change's landing time (issue #743; it ran from the
  change's first commit before); rework rate is the share
  of merged changes whose subject is a `fix:`. Where changes land on another
  branch and reach main as squashes, `langspan.dashboardLanded` names that
  branch: its landings are the changes, and a squash's tree ties each to its
  release (issue #724).
- **Local transcripts**, through `langspan tokens`'s reader and its bounds:
  token counts per message. Text is parsed past and dropped.

**GitHub data only through the person's own `gh`, and off by default.** Change
failure rate, recovery time, the backlog and flow need GitHub. The switch is
stored as LangSpan's other settings are, in Git's configuration
(`git config langspan.dashboardGithub true` in the repository at `--root`,
read with `git config --get` as the push route reads its setting), not in a
new file (owner, 28 Nov 2026). With it on, the dashboard server runs the
installed `gh` CLI with read-only `gh api` GET requests for the repository
its origin remote names: main's completed CI runs, issues and pull requests.
`/api/value` reports `github.state` as `no_cli` (`gh` not found), `off`,
`signed_out` (`gh auth status` fails; only its exit code is read), `on` or
`error` with the reason, and the command that turns it on, so the page can
show which step is done. Credentials stay with `gh`; LangSpan never
runs `gh auth token`, reads `gh`'s configuration or stores a credential. Of
each answer it keeps numbers, times, states and label names; titles are
matched against fixed patterns (Conventional Commits types, the backlog's
kinds) and never stored, shown or sent on. Change failure rate is failed main
runs over completed ones (main's CI stands in for production); recovery runs
from the first failed run of a red streak finishing to the next green run
finishing.

**Person-touches per change stays unmeasured.** The page says so under
LangSpan at work. A record of each time a person steps in is separate work.

### What each panel shows when a source is off or failing

| Panel | Sources | Off | Failing |
| --- | --- | --- | --- |
| Value delivered | Git | Not applicable: Git is always read. | Error state with the reason and a retry. |
| Delivery performance | Git (releases, lead time, batch size), GitHub (failure rate, time to restore) | Releases and lead time show; the two GitHub keys and charts say how to turn the setting on. | The failing keys show "Not read" with the reason and its charts the error state; the others show. |
| Work mix | Git | Not applicable. | Error state with the reason and a retry. A work-mix file that can't be read says why, and no target is drawn; with no file, the default applies. |
| Backlog | GitHub, the ranking file on the landing branch | The panel says how to turn GitHub data on. | Error state with the reason and a retry. A ranking file that is missing or refused says why under the counts. |
| Coordination | Coordinator log, Git | Not applicable. | An unreachable coordinator gives the error state with the reason and a retry, as `/api/state` does (503). |
| How these are measured | Fixed text | Always shown. | Always shown. |

A window with no data is empty, not zero: "No value yet" until the first
4-hour window closes.

### STRIDE for the `gh` boundary

| Threat | Control | Residual risk |
| --- | --- | --- |
| **Spoofing**: another program answers as `gh` | `gh` is found on the dashboard's `PATH` at each reading and run by its absolute path, never through a shell. The repository's owner and name come from the origin remote and must match `[A-Za-z0-9._-]+/[A-Za-z0-9._-]+`, passed as one argument. | A same-user process can put another `gh` first on `PATH`, or answer with made-up data; the figures are the owner's own measurement, not evidence for anyone else. |
| **Tampering**: issue or pull request text steers the page or an agent | GitHub text is data: titles are matched against fixed patterns and dropped, labels compared to fixed names, and nothing from GitHub reaches the page as text, a model or a briefing. Values are parsed into typed fields at the edge; a field of the wrong type drops the item and is counted. | Anyone who can file an issue or name a pull request can change the counts, as they can on GitHub itself. |
| **Repudiation** | The dashboard logs each `gh` call's endpoint, exit status and duration to stderr, not its output. Reads record nothing in the event log. | GitHub's own audit is the record of the requests. |
| **Information disclosure** | Off by default. Only GET requests; `gh` uses its own sign-in, which LangSpan never reads. Nothing new leaves the machine besides the requests GitHub already serves to that sign-in; no repository content is sent. The page shows counts and times, never titles, bodies or logins. | GitHub sees which repository the dashboard reads and when. |
| **Denial of service** | Each call has a 20-second limit and at most 8 MiB of output, with at most 1,000 items per kind; the process group is stopped at the limit. One refresh runs at a time, at most every 10 minutes, and `/api/value` serves the last good answer meanwhile. Standard input is closed and `GH_PROMPT_DISABLED=1` set, so `gh` never waits for a person. | GitHub's rate limit applies to the owner's sign-in; a refused call shows that source as failing. |
| **Elevation of privilege** | `gh` runs as the owner with GET requests only; no route, argument or setting writes to GitHub. A failure fails closed: the source reports `error` and its panels show the error state, never stale data as current. | `gh` holds whatever scopes the owner signed in with; LangSpan relies on sending only GET requests. |

## Alternatives rejected

- **Local data only.** Deriving failure rate and recovery from landing checks
  and Git tags would need no network, but the landing record covers only
  changes landed through LangSpan, and nothing local knows issues or pull
  requests. The backlog and flow panels would be empty for most teams. Local
  data stays the default; GitHub is added when the person asks for it.
- **A GitHub token in LangSpan.** A token in `config.json` or an environment
  variable would make LangSpan store and send a credential, against the
  [security rules](../engineering.md#security), and would need its own
  scopes, rotation and leak handling. `gh` already holds the person's sign-in
  and its scopes.
- **Estimated event times.** The prototype interpolated each event's time
  between session registrations. Clock anchors give exact times for every
  event that records one, so estimates are not needed; untimed events stay
  out of windows.
- **Judged readings.** Labeling a figure "holds" or "at risk" was replaced by
  the measured arrow and trend line, so the page states only what a fixed
  rule computes.

## Consequences

- `langspan live` has a Value section (owner's request, 3 December 2026) that
  draws the same answer as text, computed by the same function in the
  terminal's own process for the repository it was started in. It has the
  sections, charts and tables above, folded where the page folds them. A
  chart's trend is said in words, as a least-squares slope, rather than drawn
  as a dotted line.

- An owner can see delivery, cost and the coordinator's own work on one page,
  with GitHub figures only after turning them on.
- Trends reflect the whole process, not LangSpan alone. The controlled test
  is the only panel that isolates LangSpan; the methods section says so.
- Tokens include work that never merged, and every change counts the same,
  whatever its size.
- Agents working at once counts the sessions of every host with hooks, as
  the coordinator saw their tool steps; a session working without a step for
  more than 10 minutes counts as idle then.
- The backlog's kinds and the review-debt figure match fixed label names
  (`bug`, `review follow-up`, `main-red`, `agentic-workflows`); a repository
  with other labels shows fewer kinds.
- Git and GitHub times are other machines' wall clocks. They give durations,
  not an order across machines.
- A new trust boundary, the `gh` child process, is recorded in the
  [threat model](../security/threat-model.md#value-view-data-and-github-through-gh).
- Left open: where the controlled test's retained results are read from
  (benchmark output lives outside the repository), and a record of
  person-touches.
