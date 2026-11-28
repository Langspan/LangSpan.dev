# Plan: m4-ids-1, `WorkspaceId` and `SessionId` for State keys (issue #369)

## Scope and slice

Issue #369 asks for `WorkspaceId` and `SessionId` newtypes (`#[serde(transparent)]`)
and for every `State` map keyed by a workspace or a session to use them.
`State` has 33 such maps (24 keyed by workspace, 9 by session; `remote_peers`,
`turns` and `turn_queues` are composite `workspace:x` keys and stay `String`).
Together their fields are referenced about 1,300 times, far over the
300-line limit for one pull request.

This pull request is the first independent slice:

1. Add the two types in a new `crates/langspan-core/src/ids.rs`, re-exported
   from `lib.rs`.
2. Key `State::workspaces` with `WorkspaceId` and `State::sessions` with
   `SessionId`, the two registries the issue's reconciliation comment names.
3. List the other 31 maps under "Not done yet" and say "Refs #369", not
   "Fixes".

If the diff for step 2 comes in well under 300 lines, I'll add the next maps
(`workspace_git`, `session_liveness`, `activity`), but only where they touch
the reserved files. Otherwise I stop at step 2.

## The types

Each type is `#[serde(transparent)]` over `String` and derives `Clone`,
`Debug`, `PartialEq`, `Eq`, `PartialOrd`, `Ord`, `Hash` and `Default`. The
derived ordering is the same as `String`'s, so map iteration order, the
snapshot and the wire bytes are unchanged. Each type has:

- `Borrow<str>` and `Borrow<String>`, so the existing `map.get(&string)` and
  `map.range(String bound)` lookups compile unchanged. This is sound because
  `Ord`, `Eq` and `Hash` agree with the inner `String`.
- `From<String>`, `From<&str>`, `From<Self> for String`, `as_str()`,
  `Display`, `PartialEq<str>` and `PartialEq<&str>`.
- `Deref<Target = str>`, to keep the slice small: a `&WorkspaceId` passes
  wherever a `&str` is taken today. It still doesn't convert one ID type
  into the other. Making ID-taking functions take the newtypes is later work.

Struct fields such as `Workspace::workspace_id` and `Session::session_id`
stay `String`. The issue scopes the change to the `State` keys.

## Test-first order

1. Write `crates/langspan-core/tests/ids.rs` first. It checks that:
   - each type serializes to and from a plain JSON string, byte for byte;
   - a `State` with one workspace and one session round-trips to the same
     JSON as before;
   - `State::workspaces.keys()` yields `&WorkspaceId` and `State::sessions.keys()`
     yields `&SessionId` (compile-time check through typed `let` bindings);
   - `get` works with `&str` and `&String`.

   Run it and watch it fail to compile because the types don't exist.
2. Add `ids.rs` and the re-export. The serde tests pass; the key-type test
   still fails.
3. Change the two `State` fields. Fix each compile error at its call site
   with the smallest edit (`.into()`, `.to_string()`, `as_str()`), then run
   clippy over all targets.
4. Run the guards: `tests/golden_stores.rs`, `tests/event_vectors.rs`,
   `tests/command_vectors.rs`, `tests/outcome_vectors.rs`, `tests/cli_golden.rs`,
   `crates/langspan-core/tests/{replay,state_snapshot,decision_golden}.rs`.
   They must pass with no fixture or golden file changed. Then run the full
   `cargo nextest run` and the doc tests.
5. Ratchets: run `--record` for `ids.rs` and `--tighten` for any baseline
   that shrank, in the same commit.

## Shared contracts touched

- The public `langspan-core` API: `State::workspaces` and `State::sessions`
  change their key type, and two new public types are exported. This is a
  Rust API change only: the wire format, the store format and the protocol
  version stay the same, and golden vectors prove it.
- `src/daemon.rs` (shared and busy): one line in `next_workspace` turns the
  key back into a `String`. Read LangSpan's briefing before editing it.
- No protocol, CLI dispatch or docs table change. No new trust boundary, so
  STRIDE doesn't apply. No new dependency.

## Files added after the first build

Three files outside the first reservation turned out to be needed:

- `tests/briefing.rs`: three `workspaces.into_keys().collect::<Vec<String>>()`
  lines no longer compile; each gets `.map(String::from)`.
- `crates/langspan-core/tests/architecture.rs`: the core's import allowlist
  doesn't include `use std::borrow::Borrow;`, which `ids.rs` needs (so that
  `map.get(&str)` keeps working) and `status.rs` needs (the `entries` page
  helper becomes generic over the key). `Borrow` is a pure trait; the line
  joins the submodule allowlist. `Deref` was dropped instead of allowed.
- `scripts/ratchets/baseline/crates/langspan-core/api.txt`: `--record` for
  `ids.rs` adds `SessionId` and `WorkspaceId` to the public-surface baseline.

## Files

Listed in the reservation. The `src` and test files listed are the
call sites that insert into these two maps, iterate their keys or build them
literally. A file that turns out to compile unchanged is left alone.
