# ADR 0058: A release pull request carries its own fixtures

**Status:** Withdrawn 23 December 2026. Decided 29 November 2026, amended
4 December 2026.

Each release used to add golden stores, state snapshots, a frozen event-type
list, a wire-field list and a `RELEASES` row to the tests. The release
workflow built them on the release pull request, so that no published version
was missing from `main`'s tests.

They held LangSpan to every earlier release's clients and stores. It has no
users to carry along yet, so a build now answers only the current protocol
version and opens only stores last written by 0.70.0 or later
([ADR 0038](0038-store-rollback.md)). A release therefore adds nothing to the
tests, and the jobs, their script and the lists are removed. Golden stores are
added by hand when a release changes the event format
([ADR 0015](0015-version-tolerance.md)). `release-record` keeps the one part
that was not about fixtures: the pull request that records a train's version
bump on `main`.
