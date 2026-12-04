# Should LangSpan retire the browser dashboard?

**Source and authority.** The owner's example proposes moving everyone to the TUI. This is a discovery exercise. The earlier direction preserved the browser dashboard while improving the terminal experience. The two statements justify investigating a new direction. Neither authorizes removing an interface in this pilot.

**Jobs and alternatives.** A developer at a terminal wants to identify a held write and its next action without switching tools. An owner away from that terminal wants to inspect delivery from a phone. Those situations have different constraints. Their relative frequency, number of users, usage of individual panels and maintenance cost across both surfaces are unknown.

| Primary evidence inspected on December 3, 2026 | What it changes |
| --- | --- |
| [#1077](https://github.com/Langspan/LangSpan.dev/pull/1077) moved lanes and inspection into Live. | Terminal overlap is real. It does not establish complete parity or a demand to remove mobile access. |
| [#993](https://github.com/Langspan/LangSpan.dev/issues/993) described a home-screen and private VPN workflow. [#1052](https://github.com/Langspan/LangSpan.dev/issues/1052) tracked verification and closed as not planned during a backlog cut. | The mobile job was explicitly requested. Closure supplies no observation that reopening the installed shortcut worked, and no measure of adoption. |
| [#953](https://github.com/Langspan/LangSpan.dev/issues/953) specified retirement of an older delivery console after parity with the product dashboard. | A retirement decision already exists for a different interface. Reusing it to authorize deleting the product dashboard would reverse its meaning. |

Search receipt: GitHub open and closed issues with `TUI in:title`, `dashboard in:title` and `"retire" "dashboard"`, plus the PR, issue bodies and close comment above. The TUI-title query returned no rows. The broader dashboard-title query returned at least twelve. These are sampled results. New tickets would require a refreshed duplicate search.

**Recommendation for the owner.** Defer retirement. Compare maintaining both surfaces, TUI-first with both supported, and retirement after a reversible migration. Start with a voluntary task observation only if authorized. Compare identifying the same blocker under terminal-only and phone-away-from-terminal conditions. Capture completion, interventions, missing capabilities and accessibility problems; ask how the person previously handled it. Even one required job with no supported replacement blocks retirement. A few successful tasks warrant further investigation, not an adoption estimate.

**Proposed issue hierarchy, local drafts only.** Group these only if the owner approves an experiment. No removal issue is ready.

| Draft | Scope and acceptance | Depends on |
| --- | --- | --- |
| Parent: decide the future of dashboard access | Record supported jobs, options, costs, access owners and a migration/rollback decision. Link #993/#953/#1052 and the test evidence. | Owner authorizes investigation and access to evidence. |
| A: compare intervention identification in Live and browser | Same seeded state and user task, independently checked against the actual blocking event. Record success, elapsed time, hints and limits. | Parent. Can run independently of B. |
| B: establish the phone and accessibility requirements | Inspect released documentation and approved device observations. Distinguish fresh results from #1052 closure. | Parent and owner-approved device testing. |
| C: recommend retain, TUI-first or retire | Reconcile A and B, cost evidence and any unsupported job. If migration is proposed, identify reversible rollout, fallback and an ADR for review. | A and B. |

Proposed area H and research/enabler scope, with priority, size and WSJF held open until the owner supplies scope and cost-of-delay evidence. Publication, customer contact and implementation of a retirement were outside this exercise.
