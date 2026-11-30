// The protocol's scenario vectors (docs/protocol/vectors, "Scenario vectors"
// in docs/protocol/README.md) through this client, against a real
// coordinator over its real socket: each step's command is sent with
// `Client.send` under the step's request ID, the outcome the client decodes
// must equal the step's `reply`, and the entries the client then reads with
// `events` must be the ones the vector's steps log. The socket and the
// coordinator's own store are what this verifies, so it runs out of process.
//
// A running coordinator reads its own clock, so a time (`*_ms`, `ms_*`) is
// compared for presence, and the workspace root is a real folder. Where an
// outcome depends on the clock, a step that logs `lease_expired`, the run
// waits out that lease's real time to live first.

import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync, readdirSync } from "node:fs";
import { test } from "node:test";

import { CoordinatorError, connect } from "../src/node.ts";
import type { Answer, Client, Command, EventLink, RecordedEvent } from "../src/node.ts";
import { startCoordinator } from "./daemon.ts";

interface Step {
  request: { request_id: string; command: { op: string; root?: string; ttl_ms?: number } };
  reply: { type: string; code?: string };
  log: RecordedEvent[];
}

interface Vector {
  log: RecordedEvent[];
  steps: Step[];
}

const vectors = new URL("../../../docs/protocol/vectors/", import.meta.url);
const names = readdirSync(vectors).filter((name) => name.endsWith(".json")).sort();

/**
 * `value` with what a running coordinator reads from its own machine
 * replaced by a marker: each time, each workspace root, and the status of an
 * observed process, which the reference coordinator probes itself (the
 * vectors' processes are made up, so it answers `exited`).
 */
function timeless(value: unknown, within = ""): unknown {
  if (Array.isArray(value)) return value.map((item) => timeless(item, within));
  if (typeof value !== "object" || value === null) return value;
  const read = (name: string, field: unknown) =>
    (typeof field === "number" && /^ms_|_ms$/.test(name)) ||
    name === "root" ||
    (within === "liveness" && name === "status");
  return Object.fromEntries(
    Object.entries(value).map(([name, field]) => [name, read(name, field) ? `<${name}>` : timeless(field, name)]),
  );
}

// The event types protocol 1 logs, as the schema lists them where it defines
// an extension event: one of any other type.
const schema = JSON.parse(readFileSync(new URL("../schema/event.schema.json", vectors), "utf8"));
const protocol1: string[] = schema.$defs.extension.properties.type.not.enum;

/**
 * Every entry of the log after `seq`, read a page at a time, as `seq` and
 * `event`. The client names `chained_events` and `opaque_events`, so no
 * entry is left out and each carries its link in the chain ("The chain" in
 * docs/protocol/README.md): its digest is recomputed here with Node's own
 * SHA-256, and each entry chains from the one before it.
 */
async function eventsAfter(client: Client, seq: number): Promise<RecordedEvent[]> {
  const recorded: RecordedEvent[] = [];
  let head: string | undefined;
  for (;;) {
    const page = await client.request({ op: "events", after: recorded.at(-1)?.seq ?? seq, limit: 20 });
    assert.ok(page.type === "events", page.type);
    if (page.events.length === 0) return recorded;
    for (const entry of page.events) {
      const { seq, event, digest, prev_digest, stored }: RecordedEvent & EventLink = entry;
      assert.ok(digest && prev_digest && stored !== undefined, `event ${seq} carries its link`);
      assert.equal(createHash("sha256").update(prev_digest + stored).digest("hex"), digest, `event ${seq}'s digest`);
      assert.deepEqual(JSON.parse(stored), event, `event ${seq}'s stored JSON`);
      if (head !== undefined) assert.equal(prev_digest, head, `event ${seq} chains from the one before it`);
      head = digest;
      recorded.push({ seq, event });
    }
  }
}

test("the scenario vectors are there", () => {
  assert.ok(names.length >= 4, `only ${names.length} vectors in ${vectors.pathname}`);
});

for (const name of names) {
  test(`${name} replays through the client against a running coordinator`, async () => {
    const vector: Vector = JSON.parse(readFileSync(new URL(name, vectors), "utf8"));
    const coordinator = await startCoordinator();
    try {
      const client = connect(coordinator.stateDir);
      // The coordinator starts its own log, as the vector's begins: `booted`.
      const boot = await eventsAfter(client, 0);
      assert.deepEqual(boot[0], vector.log[0], `${name}: the log's first entry`);
      // When each lease this run was granted ends, on this process's clock.
      const ends = new Map<string, number>();
      for (const [index, { request, reply, log }] of vector.steps.entries()) {
        const what = `${name} step ${index + 1} (${request.request_id})`;
        for (const { event } of log) {
          if (event.type !== "lease_expired") continue;
          const end = ends.get(String(event.lease_id));
          assert.ok(end !== undefined, `${what}: lease ${event.lease_id} expires, and no earlier step was granted it`);
          await new Promise((resolve) => setTimeout(resolve, Math.max(0, end - performance.now())));
        }
        // The vector's command is JSON as the wire carries it: the
        // coordinator checks it, and the cast says only that.
        const { command } = request;
        const sent = (command.root === undefined ? command : { ...command, root: coordinator.root }) as unknown as Command;
        let response: Answer;
        try {
          response = await client.send(sent, { requestId: request.request_id });
        } catch (error) {
          assert.ok(error instanceof CoordinatorError, `${what}: ${error}`);
          // The code is the contract; a coordinator may word the message
          // differently from the reference.
          assert.deepEqual({ type: "error", code: error.code }, { type: reply.type, code: reply.code }, what);
          continue;
        }
        const { outcome } = response;
        assert.equal(response.replayed, false, what);
        assert.deepEqual(timeless(outcome), timeless(reply), what);
        if (outcome.type === "admitted") {
          // The lease ends `ttl_ms` after the coordinator decided, which was
          // before this answer arrived; the margin covers a clock's rounding.
          ends.set(outcome.lease.lease_id, performance.now() + (command.ttl_ms ?? 0) + 100);
        }
      }
      // A running coordinator numbers its own entries among the requests'
      // (extension events, which a client skips), so the entries the steps
      // appended are compared in order, without `seq`.
      const appended = (await eventsAfter(client, boot.at(-1)!.seq))
        .map((recorded) => recorded.event)
        .filter((event) => protocol1.includes(event.type));
      const expected = vector.steps.flatMap((step) => step.log.map((recorded) => recorded.event));
      assert.deepEqual(timeless(appended), timeless(expected), `${name}: the log`);
    } finally {
      await coordinator.stop();
    }
  });
}
