# Where the ~40 minute path comes from

Individual observations for the push that released 0.31.2
(`7bd710666f08ca2223fa9650c09ebb1300d6aace`, 1 December 2026). Times come
from `gh api .../actions/runs/RUN` and `.../jobs` (job and step
`started_at` / `completed_at`). This is not a p50 or p95: one green pair
of runs.

The question this answers: a Rust CLI and MCP server that feels like it
takes about 40 minutes end to end — which run is that, and which
dependent steps spend the wall clock?

## The two runs on the same push

| Workflow | Run | Wall | URL |
| --- | --- | --- | --- |
| Rust checks (`check.yml`) | [46627613333](https://github.com/Langspan/LangSpan.dev/actions/runs/46627613333) | **16.2 min** (973 s) | `10:32:33Z` → `10:48:46Z` |
| Release (`release.yml`) | [46627613206](https://github.com/Langspan/LangSpan.dev/actions/runs/46627613206) | **22.6 min** (1354 s) | `10:32:33Z` → `10:55:07Z` |

They start together. The release finishes later. Neither run alone is 40
minutes. Adding a warm pull-request fast lane (~4 min median in
[README.md](README.md)) in front of a full-lane gate and then this
release lands near **mid‑30s to ~40 minutes** of cumulative clock for a
change that goes through to installable artifacts.

Windows on the same SHA
([46627613297](https://github.com/Langspan/LangSpan.dev/actions/runs/46627613297))
ran about 27 minutes and is **not** a required check or a promote gate.

## Check path (run 46627613333)

Longest chain of **dependent** work:

1. Run starts; **macOS build** begins after ~6 s runner wait.
2. macOS build executes **594 s**. Largest step: the
   `scripts/check.sh` build lane (**524 s**, ~6 m 04 s) after a cache
   restore (**12 s**). That step compiles the workspace test profile and
   writes the nextest archive.
3. Archive upload (**20 s**). Artifact `tests-macos` was **940 MB**
   (258 binaries in the archive shape CI uses). Linux's `tests-linux`
   was **2.8 GB** on the same run.
4. macOS shard jobs cannot start until the build job finishes (**~606 s**
   of prerequisite wait from run start). That wait is not idle runners
   for the whole interval; it is “needs: macOS build”.
5. Slowest shard (**macOS tests 3**, **348 s** exec): download artifact
   up to **71 s**, then the shard's tests **216 s**, plus toolchain / Go /
   pytest setup.
6. Required-looking aggregate `macOS` ends at **~956 s** from run start
   (6 s exec after the shards).

Linux's chain is shorter on this sample: build **357 s** (check step
**297 s**), then shards that finish before macOS. The merge queue and
`langspan promote` require **Linux**, Workflows and Content, not macOS
([development process](../../development-process.md#integration)), so
the **merge gate** on a full-lane commit tracks Linux (~10 min here),
while **workflow completion** tracks macOS (~16 min).

### Lead: test-profile build and archive

On CI, `CARGO_INCREMENTAL` is `0` and the build cache keeps dependencies,
not the workspace's own crates
([check.yml](../../../.github/workflows/check.yml)). A one-line edit in
production code still forces a full workspace test build into the
archive on every full-lane run. Local incremental measurement on a dirty
shared checkout failed compile for unrelated reasons and is not a
number.

| Delete or move? | Failure it catches | Already proved earlier? | Predicted wall save on this sample |
| --- | --- | --- | --- |
| Drop uploading the nextest archive; shards rebuild | Shards would no longer run **exactly** the build job's binaries | No — identity of the archive is the point of the build/shard split | Loses 20–70 s of upload/download; **adds** another multi-minute compile per shard → net worse |
| Stop requiring macOS for anything on the promote path | Already true for promote | Yes — ruleset | **0** for promote; ~6 min less for “workflow green on macOS” only |
| Shrink or strip the archive | Transfer time only | Build still needed | Roughly proportional to size; Linux 2.8 GB downloads were **30–72 s** |

Six time shards with dry runs skipped (measured in
[shards.md](shards.md)) cut **test** time after the build (~19 s Linux /
~41 s macOS on the balancer), not the 524 s build.

## Release path (run 46627613206)

Longest chain:

1. **Release pull request, tag and draft** ends ~**19 s** from run start.
2. **Third-party licence notices** starts ~21 s in, **112 s** exec
   (**72 s** `cargo install cargo-about`, **15 s** generate). Uploads
   `THIRD-PARTY-LICENSES.html`.
3. All four **Build \*** jobs `needs: [release-please, notices]`, so they
   sit until notices finishes (**~126 s** wait from run start) even
   though they only **download** notices at packaging time, after
   `cargo build --release`, demo and SBOM.
4. Longest target: **Build x86_64-apple-darwin**, **1064 s** exec
   (**857 s** build, **148 s** SBOM including `cargo install
   cargo-cyclonedx`, demo ~18 s).
5. Publish / verify / npm / Homebrew trail the last build; npm ended at
   **~1353 s** from run start.

### Lead: notices blocks the four builds

| Delete or move? | Failure it catches | Already proved earlier? | Predicted wall save on this sample |
| --- | --- | --- | --- |
| Drop `notices` from `build.needs`; keep download before Package (or a thin package job that needs build + notices) | Missing or empty licence HTML in the tarball | Not until Package | **~100–120 s** on the critical path (builds start with release-please, ~overlap notices entirely). Next-longest parallel work after that cut is still the **857 s** Apple build, so end-to-end release stays far above 60 s |
| Install `cargo-about` from a binary instead of `cargo install` | Same notices file | Same | Notices job **~72 s** → a few seconds; builds start earlier by roughly that amount |
| Move or binary-install CycloneDX off the longest build job | SBOM / attestations | Provenance still required at publish | Up to **~148 s** on the longest target after the compile |

Removing the notices→build edge does **not** get release under 60 s. The
remaining floor on this sample is an **~14 minute** coldish
`cargo build --release` on `x86_64-apple-darwin` plus verify.

## Cumulative clock (same SHA)

| Stage | What to read | This sample |
| --- | --- | --- |
| Ordinary PR feedback | Fast lane (not this push) | ~4 min median historically ([README.md](README.md)) |
| Full merge-gate (required) | Linux (+ Workflows, Content) | Linux ready ~**10.3 min** here |
| Workflow completion (macOS) | Run 46627613333 | **16.2 min** |
| Release to npm / Homebrew / install script | Run 46627613206 | **22.6 min** parallel with checks |
| Cumulative if PR → gate → release are serial in a human plan | Sum of stages | About **4 + 10 + 23 ≈ 37 min** (order-of-magnitude; queueing and promote not included) |

Deliberate human holds (CLA, review, promote red notes) are separate and
are not in these two runs' job timestamps.

## What to change first

1. **Largest deletable dependency on the release critical path:**
   `build.needs` including `notices` while notices is only consumed at
   Package — predict **~2 minutes** saved; verify on the next release
   run's build `started_at` vs notices `completed_at`.
2. **Largest remaining floor:** release `cargo build --release` on the
   slowest target (~14 min here) and the check full-lane test-profile
   build (~6 min on macOS). Those need a different proof shape (cache
   policy, fewer artifacts, or not rebuilding the world) — not a shard
   count bump.

The six-shard / TypeScript overlap tip (`7b0d05c2`) attacks shard and TS
serial waits. It does not remove the two floors above.
