# The Value page from real data (issue #743)

The dashboard's Value page served by `langspan dashboard` from this
repository's own data on 29 November 2026, drawn in headless Chrome by
`scripts/dashboard-browser-check.mjs` in its read-only mode. No figure was
made up or pinned: every number on the screenshots came from the sources
below at the time shown on the page ("measured Sun 7:03 AM" to "7:08 AM",
local time).

## Sources

- **Git**: a clone of this repository fetched from GitHub, with
  `origin/main` at `3258284a` (latest tag `v0.15.1`) as the release branch
  and `origin/trunk` at `1cc9f483` as the landing branch
  (`git config langspan.dashboardLanded origin/trunk`, set in the clone
  only). The work-mix target and the WSJF ranking were read from
  `.langspan/work-mix.json` and `.langspan/wsjf.json` on `origin/trunk`.
- **GitHub**: on in the clone (`git config langspan.dashboardGithub true`),
  read through the owner's `gh` sign-in: main's CI runs and the open issues
  of `Langspan/LangSpan.dev`.
- **Coordinator log**: the coordinator of the shared checkout the agents
  work in, read through its socket with read-only commands.

## The run

```sh
cargo build -p langspan --bin langspan
node scripts/dashboard-browser-check.mjs --binary target/debug/langspan \
  --browser "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" \
  --out OUT --state-dir STATE_DIR --root CLONE --onto origin/main
```

At 390, 820, 1024, 1280 and 1680 px in the light and dark themes, each of
the 10 checks "five sections, none failed" passed, each with the page's
accessibility and layout rules (names, labels, headings, unique IDs, text
contrast, no page-level overflow), and the page made no request beyond its
own origin and raised no error. Kept here, the four sizes the issue names:

| | 390 px | 1280 px |
| --- | --- | --- |
| Light | [value-light-390.png](value-light-390.png) | [value-light-1280.png](value-light-1280.png) |
| Dark | [value-dark-390.png](value-dark-390.png) | [value-dark-1280.png](value-dark-1280.png) |

What the page showed, in its five sections:

1. **Value delivered**: 56 features and 47 fixes released in the last 24
   hours; 80 features and fixes waiting for a release (54 and 26), 20 of
   them not yet on `main`, the oldest landed 8.5 hours before; 18 releases
   in the 7 days, from `v0.1.0` to `v0.15.1`, each with its features and
   fixes.
2. **Delivery performance**: 2.6 releases a day (elite), lead time 2.4
   hours from landing to release (elite), change failure rate 12 % of 874
   main CI runs (medium), time to restore 1 minute (elite), each with its
   line of days; a median of 18 landings per promotion over 8 promotions.
3. **Work mix**: 362 landings in 24 hours and 664 in 7 days, features at
   30 % and 29 % against the 70 / 20 / 10 target.
4. **Backlog**: 43 open issues (24 stories, 3 bugs, 10 enablers, 6 epics);
   36 of the 41 ranked issues open, the 10 with the highest WSJF listed.
5. **Coordination**: overlaps settled, interface notices, agents working at
   once and landings per agent from the coordinator log.

## Limits

- The first `/api/value` request after the dashboard starts read the whole
  coordinator log and GitHub, and took longer than the page's 60-second
  wait in a first run: every region showed "The value data could not be
  read … no answer within 60 s" with **Read it again**, and the next
  request answered. The run kept here presses **Read it again** when that
  happens, as a person would. A faster first read is separate work.
- Time to restore and change failure rate count every workflow on `main`,
  as ADR 0045 records; one minute to restore says a green run of some
  workflow followed a red one, not that a broken change was repaired.
- "Released changes that later needed a fix" and "how often a person steps
  in" are not measured; the page says so.
- In the same run, the Live view's own audit failed at 390 px (tap targets
  under 24 px in the session list) and in its popover (a heading level
  skipped). Those are the Live view's, which this issue does not change.
- The figures are this repository's, for one week, as agents worked; they
  are not a claim about LangSpan's effect.

The computation of each measure is tested without a browser:
`src/value/history.rs` (releases by kind, waiting work, promotions and
batch size, lead time from landing), `src/value/dora.rs` (the days and the
bands at their edges), `src/value/ranking.rs` (WSJF, the file's bounds and
the open top ten), `src/value/github.rs` (open issues by type),
`src/value/policy.rs` (the default target), `tests/value-view.test.mjs`
(the page's model of each section) and `tests/dashboard_value.rs` (the
served answer from a real dashboard, daemon and Git repository).
