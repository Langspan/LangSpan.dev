# ADR 0021: No badge in pull requests

**Status:** Not building. Decided 25 November 2026.

## Context

A coordination tool could append its badge to pull requests that agents open.
The capability review of 25 November 2026 ([roadmap](../roadmap.md),
row F9) recommends not building it.

## Decision

LangSpan does not add a badge, link or other text to pull requests, commits
or any other content an agent or person writes.

The reasons: it is promotion, not coordination; it changes the owner's work
without a command the owner ran for that purpose
([engineering practice](../engineering.md)); and LangSpan does not open or
edit pull requests at all.

**Amended 4 December 2026.** Keep user-authored work free of unsolicited badges
and promotional footers. When the owner requests or enables promotion,
`langspan promote` writes the title and body for its own pull request. The release
workflow owns its release pull request. Revisit if another command proposes to
append text to someone else's work.
[ADR 0054](0054-landing-gate-declared-in-the-repository.md)
[ADR 0058](0058-a-release-pull-request-carries-its-fixtures.md)

**Amended 23 December 2026.** `promote` was removed
([ADR 0054](0054-landing-gate-declared-in-the-repository.md#promotion-removed-23-december-2026)).
The only pull request text LangSpan sends is the title and body given to
`ship --pr`.

## Consequences

Row F9 stays unbuilt in the [roadmap](../roadmap.md), with this record as the reason.
