# Architecture sources and adoption decisions

Reviewed December 3, 2026. The local skill is original guidance derived from LangSpan's ADRs, implementation and experiments. The following resources informed its design.

| Resource inspected | Decision and operational footprint |
| --- | --- |
| Matt Pocock, MIT, revision [58af1d77](https://github.com/mattpocock/skills/tree/58af1d77d729302e277e034758973e42561a63f8/skills/engineering). Read `codebase-design`, its alternative-design exercise, `improve-codebase-architecture`, `domain-modeling`, plugin manifest and license. | Adapt the comparison of caller obligations and the use of domain terms to distinguish states. Upstream prompts request subagents, glossary/ADR updates and a temporary HTML report opened through the OS. The collection's Node development dependencies serve packaging. This adaptation uses Markdown and existing ratchets and requires none of those side effects or tools. |
