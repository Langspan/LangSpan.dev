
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

function timeless(value: unknown, vector = false, within = ""): unknown {
  if (Array.isArray(value)) return value.map((item) => timeless(item, vector, within));
  if (typeof value !== "object" || value === null) return value;
  // The live daemon anchors the session to wall time. The pure core vectors have no clock anchor.
  if (!vector && within === "session") {
    const contact = "last_contact_wall_ms" in value && value.last_contact_wall_ms;
    assert.ok(typeof contact === "number" && Number.isSafeInteger(contact) && contact > 0);
  }
  const fields = vector && within === "session" ? { last_contact_wall_ms: 1, ...value } : value;
  const read = (name: string, field: unknown) =>
    (typeof field === "number" && /^ms_|_ms$/.test(name)) ||
    name === "root" ||
    (within === "liveness" && name === "status");
  return Object.fromEntries(
    Object.entries(fields).map(([name, field]) => [
      name, read(name, field) ? `<${name}>` : timeless(field, vector, name),
    ]),
  );
}

const schema = JSON.parse(readFileSync(new URL("../schema/event.schema.json", vectors), "utf8"));
const protocol1: string[] = schema.$defs.extension.properties.type.not.enum;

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

interface GrantedLease {
  session_id: string;
  paths: readonly string[];
  ttl_ms: number;
}

interface EditingRow {
  path?: unknown;
  session_id?: unknown;
  expires_in_ms?: unknown;
}

async function waitForLeaseExpiry(
  client: Pick<Client, "request">,
  lease: GrantedLease,
): Promise<void> {
  const paths = new Set(lease.paths);
  const deadline = performance.now() + lease.ttl_ms + 30_000;
  for (;;) {
    const outcome = await client.request({ op: "dashboard" });
    assert.ok(outcome.type === "dashboard", outcome.type);
    const editing = Array.isArray(outcome.dashboard.editing) ? (outcome.dashboard.editing as EditingRow[]) : [];
    const active = editing.filter(
      (row) => row.session_id === lease.session_id && typeof row.path === "string" && paths.has(row.path),
    );
    if (active.length === 0) return;
    if (performance.now() >= deadline) {
      assert.fail(`lease for ${lease.session_id} (${lease.paths.join(", ")}) remained active past deadline`);
    }
    const remaining = active.reduce(
      (max, row) => Math.max(max, typeof row.expires_in_ms === "number" ? row.expires_in_ms : 50),
      0,
    );
    await new Promise((resolve) => setTimeout(resolve, Math.min(50, Math.max(10, remaining))));
  }
}

test("waitForLeaseExpiry waits until coordinator dashboard no longer lists the lease as active", async () => {
  let polls = 0;
  const fakeClient: Pick<Client, "request"> = {
    async request(command) {
      assert.equal(command.op, "dashboard");
      polls++;
      const editing =
        polls < 3
          ? [{ workspace_id: "app", path: "src/api.rs", session_id: "claude-code.alice", expires_in_ms: 5 }]
          : [];
      return { type: "dashboard", dashboard: { editing } };
    },
  };
  await waitForLeaseExpiry(
    fakeClient,
    { session_id: "claude-code.alice", paths: ["src/api.rs"], ttl_ms: 0 },
  );
  assert.equal(polls, 3);
});

test("the scenario vectors are there", () => {
  assert.ok(names.length >= 4, `only ${names.length} vectors in ${vectors.pathname}`);
});

for (const name of names) {
  test(`${name} replays through the client against a running coordinator`, async () => {
    const vector: Vector = JSON.parse(readFileSync(new URL(name, vectors), "utf8"));
    const coordinator = await startCoordinator({ LANGSPAN_TEST_INDEX_FILES_PER_PASS: "0" });
    try {
      const client = connect(coordinator.stateDir);
      const boot = await eventsAfter(client, 0);
      assert.deepEqual(boot[0], vector.log[0], `${name}: the log's first entry`);
      const leases = new Map<string, GrantedLease>();
      for (const [index, { request, reply, log }] of vector.steps.entries()) {
        const what = `${name} step ${index + 1} (${request.request_id})`;
        for (const { event } of log) {
          if (event.type !== "lease_expired") continue;
          const lease = leases.get(String(event.lease_id));
          assert.ok(lease !== undefined, `${what}: lease ${event.lease_id} expires, and no earlier step was granted it`);
          await waitForLeaseExpiry(client, lease);
        }
        const { command } = request;
        const sent = (command.root === undefined ? command : { ...command, root: coordinator.root }) as unknown as Command;
        let response: Answer;
        try {
          response = await client.send(sent, { requestId: request.request_id });
        } catch (error) {
          assert.ok(error instanceof CoordinatorError, `${what}: ${error}`);
          assert.deepEqual({ type: "error", code: error.code }, { type: reply.type, code: reply.code }, what);
          continue;
        }
        const { outcome } = response;
        assert.equal(response.replayed, false, what);
        const expectedReply = reply.type === "conflict" ? { ...reply, semantic_status: "cold" } : reply;
        assert.deepEqual(timeless(outcome), timeless(expectedReply, true), what);
        if (outcome.type === "admitted") {
          leases.set(outcome.lease.lease_id, {
            session_id: outcome.lease.session_id,
            paths: outcome.lease.paths,
            ttl_ms: command.ttl_ms ?? 0,
          });
        }
      }
      const appended = (await eventsAfter(client, boot.at(-1)!.seq))
        .map((recorded) => recorded.event)
        .filter((event) => protocol1.includes(event.type));
      const expected = vector.steps.flatMap((step) => step.log.map((recorded) => recorded.event));
      assert.deepEqual(timeless(appended), timeless(expected, true), `${name}: the log`);
    } finally {
      await coordinator.stop();
    }
  });
}
