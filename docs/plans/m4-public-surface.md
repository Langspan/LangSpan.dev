# Plan: reduce the `langspan` crate's public surface (#372)

Task `m4-public-surface`, item rem-72 of epic #304, milestone M4 Tighten.

## Where it starts

- The ratchet (`scripts/ratchets.py`, row `pub`) counts 948 production `pub`
  items in the `langspan` crate (baseline rows under `scripts/ratchets/baseline/src/`).
  The issue asks for under 550, a lowered baseline and every test unchanged.
- 91 files under `src/` declare a `pub` item, field or `use`. The binary's own
  files (`src/main.rs`, `src/cli/{check,flags,help,hook,land,local,request,run,serve}.rs`,
  `src/cli/run/`) declare none; they reach the library as `langspan::…`.
- Outside the library, `tests/*.rs` and those binary files name these top-level
  modules: adopt, antigravity, auto_check, autostart, between_steps, claude_code,
  cli, client, codex, commit, count, cursor, daemon, dashboard, definitions, demo,
  gemini_removed, git, graph, guidance, hook, install, integrate, journal, landing,
  mcp, notify, observer, process, protocol, regions, remote, shell, skill,
  status_line, store, test_output, text, today, and the aliases recent and since.
- Named by nothing outside the library: clock, local_day, breaks, index_file,
  binary_version, service, user_install, formatter, rewrite, report, spool, and the
  alias trail.
- Already private modules (ids, zone, hosts, fs, sha1, lines, reformat, briefing,
  wait) still declare their items `pub`; nothing checks that today.

## What changes

Visibility only: `pub` becomes `pub(crate)` (or is dropped where an item is used
only in its own module). No item moves, is renamed, retyped or deleted.

1. `src/lib.rs`: add `#![warn(unreachable_pub)]` (clippy's `-D warnings` makes it
   an error), and make the modules no test or binary names `pub(crate) mod`.
   `src/main.rs` gets the same lint, so the binary's modules stay unexported.
2. Inside private and `pub(crate)` modules, the compiler's own `unreachable_pub`
   suggestions turn each `pub` item, field and `use` into `pub(crate)`
   (`cargo fix --lib --allow-dirty`, machine-applicable edits, reviewed by diff).
3. Inside modules that stay `pub`, items whose name appears in no test and no
   binary file become `pub(crate)`. Each compile error from a test or the binary
   puts the named item back to `pub`; each `private_interfaces` warning puts back
   the type a still-public signature needs; each new `dead_code` warning (an item
   used only by its own `#[cfg(test)]` code) puts that item back to `pub`, so no
   attribute or code is added.
4. Kept public on purpose: everything in `src/protocol.rs` (wire records: the
   issue says event, command and outcome records stay plain public data; the
   core's records are not in this crate), the `langspan::Error` alias, and every
   item a test in `tests/` or the binary names.
5. `python3 -I -B scripts/ratchets.py --tighten` for every changed file, in the
   same commit, so the crate's `pub` allowance falls to the new count (target:
   under 550).
6. `docs/engineering-standard.md`: the "Information hiding" row names the
   `unreachable_pub` lint beside the public-surface ratchet as its check.

## Test-first order

1. Add the lint to `src/lib.rs` and run
   `cargo clippy --workspace --all-targets --locked -- -D warnings`: it fails on the
   `pub` items of the private modules (the check that keeps them private).
2. Apply steps 1–4 until clippy, `cargo build --workspace --all-targets` and the
   second clippy pass from docs/engineering.md are clean.
3. Run the ratchet: it reports the crate's `pub` count below its baseline
   ("can be tightened"); tighten, and `--check` passes with the lower baseline.
4. Full `cargo nextest run --workspace --locked` and `cargo test --doc`, with no
   test file changed: the golden, contract and property tests pass unchanged.
5. `git diff --word-diff` shows only `pub` → `pub(crate)` (and baseline numbers).

## Shared contracts touched

- None of the wire formats: `src/protocol.rs` is not edited, no schema, golden
  vector or test changes.
- The library's Rust API shrinks; its only users are this repository's tests
  and binary, and every item they name stays public.
- Many source files are touched by one-word edits, among them shared ones
  (`src/hook/*`, `src/cli/render.rs`, `src/daemon.rs`, `src/install.rs`,
  `src/shell.rs`). The edits are on declaration lines only, so a concurrent change
  to the same file conflicts only where it edits the same declaration.

## Reservation widened after merging main

Main (bd0be771) added files since this plan: `src/ownership.rs` and
`src/ownership/*`, `src/store/{chain,paging,reads,replay,report_reader,scan}.rs`,
`src/mcp/{args,frame,tool_list}.rs`, `src/shell/{parse,snapshot}.rs`,
`src/install/{plan,settings}.rs` and `src/tokens.rs`, and the crate now has
about 967 `pub` items. These files sit in private or newly `pub(crate)` modules,
so the crate-wide `unreachable_pub` lint flags their `pub` items and they get the
same one-word edits, with their baseline rows tightened. `src/commit.rs` no longer
exists (it moved to `src/ownership/commit.rs`).

## Size, and the slice this pull request lands

Step 3 as a blanket edit followed by putting back whatever the tests and the
binary name came to roughly 180 definitions to restore in the first round, with
more behind them, far over the ~300-line guide. So the first pull request is the
slice: steps 1–2, "Refs #372".

- Landed: the `unreachable_pub` lint in `src/lib.rs`; plain `mod` (at the crate
  root, visible to the whole crate) for clock, local_day, breaks, binary_version,
  service, formatter, report and spool, and plain `use` for the `trail` alias; and
  `pub(crate)` for the `pub` items of private modules whose items no public path
  re-exports. The crate's count falls from 967 to 834.
- Kept public in this slice: `rewrite` and `user_install` (`rewrite::Notes` and
  `user_install::HostFiles` appear in public signatures), and every file in a
  private module whose items a public module re-exports with `pub use` (the
  hook, install, mcp, shell, ownership, graph and store submodules, hosts/port,
  ids/registration, fs/input), plus the `Store` methods in private `store/*`
  files, which tests call.
- `src/main.rs` doesn't get the lint: it includes `tests/support/golden.rs`,
  whose `pub` items cannot be reachable in a binary, and test files stay unchanged.
- Left for the next slices: step 3 (items in public modules that no test and no
  binary file names), the `pub use` re-exports nothing outside the crate uses,
  and the target of under 550.
