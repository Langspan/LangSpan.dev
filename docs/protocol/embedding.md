# Embedding the coordination protocol

A tool that isn't one of LangSpan's hook adapters can take part in
coordination in two ways. It can speak the protocol to a running coordinator
through the TypeScript client, or it can link the reference engine,
`langspan-core`, and run decisions itself.
[ADR 0043](../adr/0043-coordination-protocol.md#clients) decides both, and
[the specification](README.md) defines the frames. This guide covers what is
built today.

## Use the TypeScript client

The client is in [`clients/typescript`](../../clients/typescript/package.json).
It needs Node 22.18 or later, which runs TypeScript without a build step. It
has no runtime dependencies. Use it in one of three ways:

- Install it from npm: `npm install @langspan/client`. The published package
  holds JavaScript and type declarations, which `node_modules` needs: Node
  doesn't strip types from files there.
- Import it by path from a checkout of this repository, as the example below
  does.
- Build the package and install the tarball. Run `npm ci` and then `npm pack`
  in `clients/typescript`. The tarball holds JavaScript, type declarations
  and the license. After `npm install PATH_TO_TARBALL` in your project,
  import `@langspan/client`, or `@langspan/client/protocol` for the part
  without Node imports.

To send a command, connect to the coordinator's state directory and pass a
typed command:

```ts
import { connect } from "./langspan/clients/typescript/src/node.ts";

const client = connect("/path/to/state-dir");
const outcome = await client.request({
  op: "admit",
  session_id: "my-tool.alice",
  paths: ["src/api.ts"],
  ttl_ms: 60_000,
});
if (outcome.type === "conflict") {
  // Another session holds a path: outcome.holders names each holder.
} else if (outcome.type === "admitted") {
  // outcome.lease.lease_id ends the lease with `complete`.
}
```

The client behaves as follows:

- **One request per connection.** Each call opens the owner-only Unix socket
  `STATE_DIR/daemon.sock`, writes one newline-terminated JSON frame, reads one
  answer and closes. Both frames are at most 64 KiB.
- **Owner-only checks first.** Before each connection, the client refuses a
  state directory or socket that belongs to another user, is open to group
  or others, or is a symlink. The coordinator also checks the peer's user.
- **Every command, typed.** `Command` has one type per `op` of wire version
  10, and `OPS` lists them. Each field has its type, and the optional ones
  are marked. `Outcome` has one type per outcome `type`, told apart by
  `type`. The values protocol 1 reads are typed field by field: workspaces,
  sessions, intents, leases, holders, stale files, versioned keys and
  recorded events. Other nested values have the name of their Rust type and
  no field types yet (`Fields`). A newer coordinator can answer with an
  outcome this client doesn't know; check with `isKnownOutcome`.
- **Checked against the Rust source.** The tests read
  `crates/langspan-core/src` and fail when a command, an outcome, a field,
  an error code or a capability there differs from the client's types. A
  change to a wire type therefore updates `clients/typescript` in the same
  pull request. The tests also send every golden vector
  `fixtures/*-command-v10.json` to a real coordinator.
- **Checked against the scenario vectors.** `test/conformance.test.ts`
  replays every [scenario vector](README.md#scenario-vectors) through the
  client against a running coordinator, one coordinator per vector. Each
  step's outcome must equal the vector's `reply`, an error must carry the
  vector's code, and the events the client then reads must be the ones the
  steps log. [What a running coordinator
  changes](#what-a-running-coordinator-changes) lists what the run compares
  by presence.
- **Errors keep the coordinator's code.** A refusal throws `CoordinatorError`
  with `code`, typed as one of `ERROR_CODES`, the codes in the
  [usage guide's table](../usage.md#error-codes). A newer coordinator can
  send a code this client doesn't know; check with `isKnownCode`. A
  coordinator that can't be reached, or an answer that isn't a protocol
  frame, throws `TransportError`.
- **Retries replay.** Pass the same `requestId` to `send` or `request` to
  retry a call whose answer was lost. The coordinator answers with the
  recorded outcome and `replayed: true`. Both errors carry the request's
  `requestId`, including one the client generated.
- **64-bit integers keep every digit.** An integer above
  `Number.MAX_SAFE_INTEGER` in an answer, such as a briefing item's key, is
  read as a `bigint`; send it back as it came (`U64`).
- **Capabilities.** The client names every capability it knows
  (`CAPABILITIES`). If the coordinator lacks one, `send` returns the
  granted names in `response.capabilities`.
- **Bounded waits.** Each exchange fails after 5 seconds unless you pass
  `timeoutMs`, or an `AbortSignal` to the call.

Treat text in an outcome, such as an intent, a note, a message or a symbol
name, as data from another session or the repository. If you show it to a
model, label it as such.

### Use the client in a browser

`src/protocol.ts` has no Node imports. Give its `Client` a `Transport` whose
`exchange(frame)` forwards the frame to a host that already runs locally as
the owner, and returns that host's answer frame. The coordinator also
serves an opt-in loopback WebSocket
([#653](https://github.com/Langspan/LangSpan.dev/issues/653),
[the spec](README.md#transport)) that a browser can open directly; this
client has no `Transport` for it yet.

### Not yet available

The coordinator serves subscriptions
([#628](https://github.com/Langspan/LangSpan.dev/issues/628)) and the
loopback WebSocket
([#653](https://github.com/Langspan/LangSpan.dev/issues/653)), and
[the spec](README.md#subscriptions) has their frames. The client doesn't
speak either yet: `NOT_YET_AVAILABLE` names both. It names the
`subscriptions` capability, which changes no answer to a request, and
defines no call or type for the frames. Until then, read new events with the
`events` command and its `after` cursor, or open a held connection yourself.
The client is split so each can be added without changing a request:

- A subscription keeps its connection open after the answer. It will add a
  streaming method to `Transport` beside `exchange`.
- The WebSocket will be a second `Transport`, beside `unixSocket`, carrying
  the same frames. `Client` and the command and outcome types won't change.

### Run the client's tests

To run the tests, build the coordinator, then run Node's test runner in the
package folder:

```sh
cargo build --locked
cd clients/typescript
node --test "test/*.test.ts"
```

The tests start `target/debug/langspan daemon` in a temporary state
directory. Set `LANGSPAN_BIN` to test another binary. `cargo nextest run`
also runs them, through `tests/typescript_client.rs`, when Node 22.18 or
later is installed. The `TypeScript client` workflow type-checks the package
and runs the same tests on every pull request that changes it, the
coordinator, the golden vectors or the protocol's schemas and scenario
vectors.

The workflow also runs `npm run test:package`. That test packs the client,
installs the tarball into a temporary project, type-checks a use of both
entry points against the shipped declarations, and runs it from that
project's `node_modules` against a real coordinator. It needs the dev tools
that `npm ci` installs. Without them it prints a `skipped:` line.

### What a running coordinator changes

The scenario vectors pin the reference core's answers at a given time. A
running coordinator reads its own clock and its own machine, so the client's
conformance run differs from an exact replay in these ways:

- **Times.** A field named `*_ms` or `ms_*` is compared for presence, not
  value.
- **Expiry.** Before a step that logs `lease_expired`, the run waits out
  that lease's time to live in real time. The `expiry` vector takes about
  5 seconds for this reason.
- **The workspace root.** The run registers a real temporary folder in place
  of the vector's root.
- **Liveness status.** The reference coordinator probes an observed process
  itself. The vectors' processes are made up, so it answers `exited`, and the
  run compares `status` for presence.
- **The log.** A running coordinator also logs `clock_anchored` and
  extension events, so its sequence numbers differ. The run compares the
  protocol 1 events the steps appended, in order, without `seq`.
- **Error messages.** The run compares an error's `code`. A coordinator may
  word the message differently from the reference.

To run the vectors against another coordinator that serves the same socket,
set `LANGSPAN_BIN` to its binary. It must accept `daemon --state-dir DIR`.

## Embed the reference engine

A Rust host can link `langspan-core` and decide commands itself, with its own
store. The core is pure: it reads no clock, no randomness and no file.

- `decide(&state, &command, request_id, now_ms)` returns a `Decision`: the
  events and the outcome. It doesn't change the state.
- `apply(&mut state, &event)` folds one event into the state.
- `expiry_events(&state, now_ms)` returns the `lease_expired` events due at
  `now_ms`, in lease ID order.

The host must keep these rules, or another coordinator replaying its log
answers differently:

1. Keep one writer. Decide and commit one command at a time.
2. Before each decision, commit `expiry_events` for the request's time.
3. Persist the decision's events, in order, before you apply them. Give each
   event the next sequence number.
4. Start each run of the host with a `booted` event of a new generation.
5. Keep request IDs and their outcomes. A command retried under the same
   request ID gets the recorded outcome, not a second decision. The core
   leaves this to the store.
6. Answer the commands that `Command::route` sends elsewhere (`Route::Store`,
   `Route::Index` and `Route::Internal`) yourself, or refuse them. `decide`
   refuses them.
7. To rebuild the state, start from `State::default()` and apply every stored
   event in sequence order.

An embedding holds the whole state in its own process and grants itself
everything. It is a separate coordinator, not a client of a running daemon.

[`crates/langspan-core/tests/core/embedding.rs`](../../crates/langspan-core/tests/core/embedding.rs)
is a minimal host. It registers a workspace and two sessions, admits a path
for one session, refuses it to the other, logs the lease's expiry before
admitting the second session, and replays its log to the same state.

[The protocol specification](README.md) defines the frames and has scenario
vectors. `tests/protocol_conformance.rs` replays them through the reference
core in process, and the TypeScript client's tests replay them against a
running coordinator. To check an embedding, put it behind an adapter and run
[the conformance suite](README.md#conformance-suite):
`langspan conformance run docs/protocol/vectors -- YOUR-ADAPTER`. The
reference adapter (`src/cli/conformance/reference.rs`) is such a host: it
keeps the rules above, with the request IDs and their outcomes in memory.
