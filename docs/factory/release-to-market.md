# Prepare a release story

Start from the product decision and the user task that changed. The product repository owns the mission, supported behavior, exact candidate, checks, release and claim evidence. The website owns public composition, brand assets, media provenance and rendered verification. Carry links across this boundary. Keep working drafts attached to the existing issue or local handoff until the owner authorizes the destination and action. [Mission](../mission.md) · [Positioning](../positioning.md) · [Implementation status](../IMPLEMENTATION_STATUS.md) · [Website instructions][site-agents]

## Decide what the release needs

| Change and audience | Smallest useful response | Acceptance before calling it ready |
| --- | --- | --- |
| Internal change with no observable effect, or a typo | Record the affected surface and a reason to skip launch work. Fix an inaccurate instruction if one exists. | Diff and release notes agree on what changed. |
| User-visible fix or new command | Draft the release note and update the relevant guide, onboarding path or README example. | Repeat the affected user task with the supported binary and environment. Record command, version, observed result and untested platforms. |
| New workflow a developer needs to understand | Choose the surface that teaches the difficult step. Use a native recording for host behavior, an interactive illustration for a decision, or a README card for a short GitHub entry point. | A new viewer can identify the action, result and next step. Verify the task behind the capture. Run keyboard, narrow-screen and reduced-motion checks on the actual asset. |
| New audience, changed positioning or measured outcome | Prepare a claim ledger, product-page or technical article draft and channel-specific announcement only where the audience has a reason to act. Include developer education or community outreach when a concrete question or use case warrants it. | The owner reviews positioning and external distribution separately. Each factual sentence has evidence for its audience, release, environment, cohort and limitations. An unsupported claim goes back to discovery. |

For each selected surface, record its owner, reason, destination, source issue and required check. A complete assessment can select zero assets. Drafting an article, posting to a community, merging the website and buying distribution are separate actions. Obtain the appropriate authorization for each external action.

## Pass a claim across the repositories

1. Link the decision, issue, PR, merge or promotion commit, candidate tree and checks. State which tests ran and which behavior they exercised. If promotion rewrites identities, retain the promotion ledger, matched tree or reviewed content mapping and identify which link is uncertain.
2. Locate the stable release whose tag contains the accepted change. Resolve the tag to a commit and check Git ancestry. Record the release URL, publication time, asset and verification result. A draft, withdrawn release, branch check or scheduled job leaves publication open. Use “proposed” for an owner decision still pending, “implemented” for a candidate, “verified” with the specific observation, and “released” with the published version. Update the packet when a release is withdrawn. [Release process](../development-process.md#withdraw-a-release)
3. For each draft claim record the user-visible statement, evidence URL, source revision, evidence type and limitation. An authentic product recording names the actual version, command, environment and edit history. Obtain consent where relevant, review private paths and identifiers, and provide captions or transcript. Use the website’s distinctions among recorded sessions, simulated inputs and authored illustrations. An image of a real binary driven by constructed hooks supports a narrower claim than a native model session. [Product storytelling](../../.agents/skills/product-storytelling/SKILL.md) · [Motion standard][motion]
4. Use the website’s existing preview and PR gates. Run the checks for the changed surface: link targets and release binary smoke test, rendered desktop/phone journey, keyboard, no-JS or reduced-motion fallback, media decoding and timing for video. Link the exact result, pending human phone review and any finding to the draft. PR assembly gives a preview. The Pages workflow deploys outside the PR event. Verify the published revision and resulting URL after an authorized deployment; social, outreach and paid channels retain their own approval. [Launch checks][launch] · [Pages deployment][pages] · [Live verification][live]
5. Agree on the adoption question before launch. For onboarding, one possible measure is newcomers completing a verified agent connection divided by newcomers who attempted that onboarding in the same observed cohort and window. Record source, missing attempts, repeat users, observation dates and denominator. With no consented cohort, record “unobserved.” Asset downloads do not identify unique users or establish activation. Return repeated confusion, escaped defects, unsupported hypotheses and decisions to withdraw or revise a claim to the originating issue. The site’s established approach avoids adding tracking. [Website maintenance][maintenance]

## Route assets using the website inventory

Inventory checked on December 3, 2026 at website main `7b80388983c38a753f5f06a9e7777ea7391865b2`. The website tracks one local repository skill under `.agents/skills/`. The 13 records in its production lockfile have different roles. Host-global installation is outside this inventory. Use the pinned record and the website's own instructions at execution time. [Lockfile][lock] · [Production guide][production] · [Historical launch review][launch-review]

| Resource | Actual integration and appropriate use |
| --- | --- |
| LangSpan Motion; approved brand kit | Repo-owned skill with a clock, decoded-frame checks, captions and phone review. Brand SVGs, logo and palette live under `assets/brand/`. Use these owners for media and identity. [Motion standard][motion] · [Brand assets][brand] |
| Stageshow | Vendored MIT/NOTICE React kit in `demo-src/vendor/stageshow`. Its built island supplies interactive illustrations. Check the rebuilt bundle and keyboard/static behavior. |
| ChanMeng SVG | MIT production card and glyph generation, checks and capture. Use `motion/cards/` and the README-card workflow for a GitHub card. |
| Product-film | MIT production rendering and audit path. The publication manifest binds selected final files to run IDs and SHA-256 digests. [Published manifest][published] |
| Living Canvas; Motion mini | Living Canvas informed original deterministic canvas code. Motion mini is a separately vendored runtime with provenance and license. Preserve that distinction when describing the visual. |
| Impeccable; Anthropic frontend-design | Page critique and composition guidance. Impeccable can use an available host skill or pinned fallback. Its optional detector was used in earlier review. Frontend-design was reviewed as source guidance. |
| Emil Kowalski; Better Motion; Rossark motion; GSAP performance | Pinned choreography, interruption, motion timing and performance references. Reference the local motion standard to settle a conflicting default. |
| Brag; Product Demo Playbook; Stageshow JS alternative | Brag informed social format and pacing. Product Demo Playbook supplied workflow guidance with no root license found in the recorded review. Stageshow JS was reviewed as an alternative. The production demo uses the existing Stageshow island. |
| Hallmark; Taste; Checklist Design | Hallmark has a report-only audit. Taste informed visual review. Checklist Design supplies review guidance and the site has its own rendered checker. Keep those findings distinct from evidence of accessibility or usability. |
| Corey Haines Marketing Skills; Product Showcase; Landing Page Guru | Website review used positioning/copy, capture planning and adoption-journey guidance respectively. `.agents/product-marketing.md` points back to core positioning; older copy is dated context. Draft content in that context and use actual captures for proof. [Marketing context][context] |

## Worked handoff from promotion to publication

The website retained a public record for core PR #1034. Its merge `00e6fc151441c7580681f12540213ef238aa90c7` occurred on December 2, 2026 at 05:31:01 UTC. Tag `v0.35.0` resolves to `02d1447fe9fa331f88bfa57d214bbf7352c3cf03` and the stable release was published at 05:54:25 UTC. The observed merge-to-publication interval is 23 minutes 24 seconds for this promotion. The promotion title describes eleven changes. It supplies no denominator for accepted customer features, AI cost or adoption. [PR #1034](https://github.com/Langspan/LangSpan.dev/pull/1034) · [Published v0.35.0](https://github.com/Langspan/LangSpan.dev/releases/tag/v0.35.0) · [Website evidence][ship]

Reproduce the inclusion and publication checks in a core checkout with those objects:

```sh
git rev-parse 'v0.35.0^{commit}'
git merge-base --is-ancestor 00e6fc151441c7580681f12540213ef238aa90c7 'v0.35.0^{commit}'
gh release view v0.35.0 --repo Langspan/LangSpan.dev --json url,publishedAt,isDraft,isPrerelease
```

**Supported release draft.** “The v0.35.0 source includes promotion #1034.” The site also has a held-edit capture from a separate two-agent run. A story that the recorded hold prevented a defect in this release has no verified link between those observations. Keep the separate provenance visible or omit that causal sequence. For this historical handoff, subsequent customer behavior and attributable productivity remain unobserved. [Recorded evidence][ship]

[site-agents]: https://github.com/Langspan/langspan.github.io/blob/7b80388983c38a753f5f06a9e7777ea7391865b2/AGENTS.md
[motion]: https://github.com/Langspan/langspan.github.io/blob/7b80388983c38a753f5f06a9e7777ea7391865b2/.agents/skills/langspan-motion/SKILL.md
[lock]: https://github.com/Langspan/langspan.github.io/blob/7b80388983c38a753f5f06a9e7777ea7391865b2/marketing/skills.lock.json
[production]: https://github.com/Langspan/langspan.github.io/blob/7b80388983c38a753f5f06a9e7777ea7391865b2/marketing/README.md
[launch-review]: https://github.com/Langspan/langspan.github.io/blob/7b80388983c38a753f5f06a9e7777ea7391865b2/docs/launch-readiness.md
[maintenance]: https://github.com/Langspan/langspan.github.io/blob/7b80388983c38a753f5f06a9e7777ea7391865b2/docs/website-maintenance.md
[brand]: https://github.com/Langspan/langspan.github.io/blob/7b80388983c38a753f5f06a9e7777ea7391865b2/assets/brand/README.md
[context]: https://github.com/Langspan/langspan.github.io/blob/7b80388983c38a753f5f06a9e7777ea7391865b2/.agents/product-marketing.md
[launch]: https://github.com/Langspan/langspan.github.io/blob/7b80388983c38a753f5f06a9e7777ea7391865b2/.github/workflows/launch-review.yml
[pages]: https://github.com/Langspan/langspan.github.io/blob/7b80388983c38a753f5f06a9e7777ea7391865b2/.github/workflows/pages.yml
[live]: https://github.com/Langspan/langspan.github.io/blob/7b80388983c38a753f5f06a9e7777ea7391865b2/.github/workflows/verify-live-marketing.yml
[published]: https://github.com/Langspan/langspan.github.io/blob/7b80388983c38a753f5f06a9e7777ea7391865b2/marketing/published-assets.json
[ship]: https://github.com/Langspan/langspan.github.io/blob/7b80388983c38a753f5f06a9e7777ea7391865b2/assets/evidence/ship-v0.35.0.json
