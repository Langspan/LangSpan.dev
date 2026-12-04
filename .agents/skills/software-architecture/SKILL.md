---
name: software-architecture
description: Design the ownership and interface of a LangSpan capability before implementation. Use when deciding where a rule belongs, which state a caller may observe, or how to keep domain policy independent of host, storage and protocol changes.
---

# Software architecture

## Load

Start with the relevant [ADR](../../../docs/architecture.md), the existing entry point and one real caller. From the [catalog](../../../docs/engineering/catalog.md): ORG-001 to ORG-004 and ORG-006. Make the wrong use impossible through structure, a restricted API or a dependency rule before writing any guidance. Load [architectural simplification](../architectural-simplification/SKILL.md) when the objective is to remove existing complexity. [Design decisions](references/design-decisions.md) works through a read-only report and a change to lease status.

## Protect first

Trace one request through its decision, durable effect and reply. Name who owns each transition and what a consumer can establish if a reply is missing. Pin a test outside the implementation for a consequential distinction.

## Method

1. Identify two changes that could arrive separately, such as changing report pagination and deciding whether an admission may proceed. Group behavior that must change together. Keep independently changing policy, persistence and presentation apart.
2. Sketch the narrowest useful operation from a caller's perspective. Include identity, errors, freshness and cancellation where they matter. Identify which storage or ordering decisions it hides and which obligations it passes on to every caller.
3. Try a plausible second design against one real change. List the modules and clients that need to know. Choose the design with a clear authoritative owner, fewer opportunities for contradictory answers and sufficient evidence to detect a regression. A function or existing type can own the rule.
4. Put decisions in the pure core and effects in their existing adapters. Check the actual direction of dependencies. Review any proposed public surface against supported CLI, hook, MCP and wire behavior.

## Tools

Run `cargo test --locked -p langspan-core --test architecture` for the crate boundary and root API. Run `python3 -IB scripts/ratchets.py --check .` for root-module edges and surface growth. These measure specific structural properties. A reviewer must judge whether the interface hides the right decisions.

## Examples

Give a report worker a read-only snapshot while the coordinator retains admission authority. For individual lease status, preserve the evidence identifying that lease, its owner and disposition. A count of closed leases cannot answer which one expired.

## Evidence and acceptance

Show a caller before and after, the rule's owner, the consequence of a second change, and an independent case that distinguishes the intended behavior from a plausible wrong design. Exercise the real adapter when persistence, host behavior or acknowledgment matters.

## Continue, stop or escalate

Proceed when the existing contract and owner can support the change. Record a costly new boundary in an ADR. Escalate changes to authority or supported semantics for the required review.

## Failure modes

Splitting every file creates more coordination work when callers must reconstruct the same rule. A public trait mirroring each private method has the same cost. Ask which decision a caller can now safely forget.
