# Deliver value first

LangSpan retired the browser Value report. For a summary of today's activity,
run `langspan today`. For monthly coordination counts, run `langspan count`.
[The retired Value view](../concepts/value-view.md) links to the historical figures.

## Land small batches

Land each change with `langspan land` as soon as it is ready.
See [Checks and landing](checks-and-landing.md).

## Work mix and per-area limits

Teams can record target shares for features, fixes and enablers in
`.langspan/work-mix.json`. For example:

```json
{"version": 2, "mix": {"feature": 70, "bug": 20, "enabler": 10}, "wip": {"per_area": 1}}
```

On an existing installation, the hook can still read the issue areas and limit
cached in `issue-areas.json`. If a prompt names an issue in an area already
at that limit, the briefing names the other sessions working there. The
retired report wrote that cache. Its contents can become stale, and a fresh
installation has no cache, so it gives no per-area WIP notice.

For work on LangSpan itself, see the repository's [backlog order](../development-process.md#backlog)
and [work-in-progress limits](../development-process.md#work-in-progress).
