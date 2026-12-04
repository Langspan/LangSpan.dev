# ADR 0057: The open core, and room for an optional team layer

**Status:** Planned, 29 November 2026
([issue #540](https://github.com/Langspan/LangSpan.dev/issues/540), roadmap
area G). No code changes. Nothing here announces a product, a price or a date.

## Context

LangSpan is open source under Apache-2.0 and runs on one machine: one daemon,
an owner-only socket, no accounts and no service
([ADR 0001](0001-local-coordination.md),
[ADR 0016](0016-hosted-service-features-out-of-scope.md)). Teams that work
across machines may one day want things a single developer doesn't: central
access control, policy across a team, retained audit records and reports
across repositories. The owner decided on 27 November 2026 to keep room for an
optional paid team layer. Choices made now, about the protocol, the state and
what ships in the core, should neither close that room nor weaken the open
source tool.

This record fixes the boundary. It makes no promise about what stays free
beyond the rules below, and it doesn't say the team layer will exist.

## Decision

**The core is open source.** Everything one developer or one machine needs is
in the open core: coordination, briefings, holds, landing, the local dashboard,
the CLI, MCP and every host adapter. Cross-machine awareness through the
repository's Git remote ([ADR 0006](0006-remote-awareness-through-git-refs.md))
is part of it.

**Candidates for an optional team layer.** These are what a team, not a
developer, needs. None is built, and none is promised:

- single sign-on and administration;
- policy controls across a team;
- audit export and retention;
- team-wide analytics, such as person-touches and evidence reports across
  repositories;
- an optional hosted relay for cross-machine coordination;
- support agreements.

**Rules.**

1. A capability that has shipped in the open core is never moved behind
   payment.
2. The local tool never requires an account or a service
   ([ADR 0016](0016-hosted-service-features-out-of-scope.md)). A team layer
   is something a team adds; it is never a step in installing or running
   LangSpan.
3. The team layer uses only the public protocol
   ([ADR 0043](0043-coordination-protocol.md)), the one anyone can implement.
   The core gets no private hook, field or behavior that only the team layer
   can use.
4. The core is not made worse to make a team layer look better: no feature is
   withheld from the core that a single developer on one machine needs.

**Contributions.** Who may contribute, and under what terms, is the contributor
license agreement work in [issue #539](https://github.com/Langspan/LangSpan.dev/issues/539).
This record doesn't decide it. A change of license for the core would need its
own ADR.

**Amended 4 December 2026.** Name the public protocol operation each proposed team
feature uses. Exercise the released local core without an account and preserve
shipped operations in the release fixtures. The owner decides where a new
capability belongs. Reopen this decision with a replacement ADR if a team feature
needs a private operation or removes a shipped local capability.
[ADR 0043](0043-coordination-protocol.md)
[ADR 0058](0058-a-release-pull-request-carries-its-fixtures.md)

## Consequences

- A new capability is judged against these rules when it is proposed: does one
  developer on one machine need it? If so, it belongs in the core.
- [ADR 0016](0016-hosted-service-features-out-of-scope.md) still holds: this
  repository builds no hosted service. A team layer would be a separate
  product on the public protocol. If it needs a decision this repository must
  make, such as a protocol extension, that gets its own ADR.
- Public text keeps to [positioning](../positioning.md): it says LangSpan is
  open source and doesn't announce a team layer, a price or a hosted service.
- Reopening a rule here needs a new ADR that replaces this one.
