# Deliver value first

LangSpan retired the browser Value report. For a summary of today's activity,
run `langspan today`. For monthly coordination counts, run `langspan count`.
[The retired Value view](../concepts/value-view.md) links to the historical figures.

## Land and promote small batches

Land each change with `langspan land`. Run `langspan promote` to see how many
landings the batch contains and how long the oldest has waited. If a required
check fails, the coordinator holds unrelated landings. Once the checks pass,
`langspan promote --merge` can merge the promotion pull request.
See [Checks and landing](checks-and-landing.md).

For work on LangSpan itself, see the repository's [backlog order](../development-process.md#backlog)
and [work-in-progress limits](../development-process.md#work-in-progress).
