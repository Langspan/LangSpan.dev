
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync, readdirSync } from "node:fs";
import { test } from "node:test";

import { Client, CoordinatorError, connect } from "../src/node.ts";
import type { Answer, Command, EventLink, RecordedEvent, Transport } from "../src/node.ts";
import { startCoordinator } from "./daemon.ts";

interface Step {
  request: { request_id: string; command: { op: string; root?: string; ttl_ms?: number; [field: string]: unknown } };
  reply: { type: string; code?: string; [field: string]: unknown };
  log: RecordedEvent[];
}

interface Vector {
  log: RecordedEvent[];
  steps: Step[];
}

const vectors = new URL("../../../docs/protocol/vectors/", import.meta.url);
const names = readdirSync(vectors).filter((name) => name.endsWith(".json")).sort();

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

interface ReplayClock {
  bootAnchorWallMs: number | undefined;
  vectorAnchored: boolean;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function clockAnchorWallMs(log: readonly RecordedEvent[]): number | undefined {
  let generation: number | undefined;
  let wallMs: number | undefined;
  for (const { event } of log) {
    if (event.type === "booted") {
      generation = typeof event.generation === "number" ? event.generation : undefined;
      wallMs = undefined;
      continue;
    }
    if (event.type !== "clock_anchored") continue;
    const anchor = isRecord(event.anchor) ? event.anchor : undefined;
    if (generation !== undefined && anchor?.generation !== generation) continue;
    const value = anchor?.wall_ms;
    assert.ok(
      typeof value === "number" && Number.isSafeInteger(value) && value > 0,
      `clock_anchored wall_ms must be a positive safe integer, got ${String(value)}`,
    );
    wallMs = value;
  }
  return wallMs;
}

function checkSessionContact(
  actual: unknown,
  expected: unknown,
  clock: ReplayClock,
  message: string,
  within = "",
): unknown {
  if (Array.isArray(actual)) {
    const expectedItems = Array.isArray(expected) ? expected : [];
    return actual.map((item, index) => checkSessionContact(item, expectedItems[index], clock, message, within));
  }
  if (!isRecord(actual)) return actual;
  let normalized: Record<string, unknown> = actual;
  if (within === "session" && isRecord(expected)) {
    if (clock.bootAnchorWallMs === undefined) {
      assert.ok(
        !("last_contact_wall_ms" in actual),
        `${message}: unanchored session must not carry last_contact_wall_ms`,
      );
    } else {
      const expectedHasContact = "last_contact_wall_ms" in expected;
      if (expectedHasContact || !clock.vectorAnchored) {
        const contact = actual.last_contact_wall_ms;
        assert.ok(
          typeof contact === "number" && Number.isSafeInteger(contact) && contact >= clock.bootAnchorWallMs,
          `${message}: anchored session must carry last_contact_wall_ms >= ${clock.bootAnchorWallMs}, got ${String(contact)}`,
        );
        if (!expectedHasContact) {
          normalized = Object.fromEntries(Object.entries(actual).filter(([key]) => key !== "last_contact_wall_ms"));
        }
      }
    }
  }
  const expectedRecord = isRecord(expected) ? expected : undefined;
  return Object.fromEntries(
    Object.entries(normalized).map(([name, field]) => [
      name,
      checkSessionContact(field, expectedRecord?.[name], clock, message, name),
    ]),
  );
}

function assertMatchesVector(actual: unknown, expected: unknown, clock: ReplayClock, message: string): void {
  const checked = checkSessionContact(actual, expected, clock, message);
  assert.deepEqual(timeless(checked), timeless(expected), message);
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

async function replayVector(client: Client, vector: Vector, root: string, name: string): Promise<void> {
  const boot = await eventsAfter(client, 0);
  assert.deepEqual(boot[0], vector.log[0], `${name}: the log's first entry`);
  const clock: ReplayClock = {
    bootAnchorWallMs: clockAnchorWallMs(boot),
    vectorAnchored: clockAnchorWallMs(vector.log) !== undefined,
  };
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
    const sent = (command.root === undefined ? command : { ...command, root }) as unknown as Command;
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
    assertMatchesVector(outcome, expectedReply, clock, what);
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
  assertMatchesVector(appended, expected, clock, `${name}: the log`);
}

function sessionClient(options: {
  bootAnchorWallMs?: number;
  replyContactWallMs?: number;
  logContactWallMs?: number;
}): Client {
  const entries: (RecordedEvent & EventLink)[] = [];
  let head = "0".repeat(64);
  const append = (event: RecordedEvent["event"]) => {
    const stored = JSON.stringify(event);
    const digest = createHash("sha256").update(head + stored).digest("hex");
    entries.push({ seq: entries.length + 1, event, digest, prev_digest: head, stored });
    head = digest;
  };
  append({ type: "booted", generation: 1 });
  if (options.bootAnchorWallMs !== undefined) {
    append({
      type: "clock_anchored",
      anchor: { generation: 1, clock_ms: 10, wall_ms: options.bootAnchorWallMs },
    });
  }
  const withContact = (contactWallMs: number | undefined) => ({
    session_id: "claude-code.alice",
    ...(contactWallMs === undefined ? {} : { last_contact_wall_ms: contactWallMs }),
    workspace_id: "app",
    generation: 1,
  });
  const transport: Transport = {
    async exchange(frame: string): Promise<string> {
      const request = JSON.parse(frame) as { request_id: string; command: Record<string, unknown> };
      const { command } = request;
      let outcome: Record<string, unknown>;
      if (command.op === "events") {
        const after = Number(command.after ?? 0);
        const limit = Number(command.limit ?? 20);
        outcome = { type: "events", events: entries.filter((entry) => entry.seq > after).slice(0, limit) };
      } else if (command.op === "workspace_register") {
        const workspace = { workspace_id: command.workspace_id, root: command.root };
        append({ type: "workspace_registered", workspace });
        outcome = { type: "workspace", workspace };
      } else if (command.op === "session_register") {
        append({ type: "session_registered", session: withContact(options.logContactWallMs) });
        outcome = { type: "session", session: withContact(options.replyContactWallMs) };
      } else {
        throw new Error(`unexpected op ${String(command.op)}`);
      }
      return JSON.stringify({
        version: 10,
        request_id: request.request_id,
        replayed: false,
        generation: 1,
        lease_valid: null,
        outcome,
      });
    },
  };
  return new Client(transport);
}

function sessionVector(options: { vectorAnchorWallMs?: number; expectedContactWallMs?: number }): Vector {
  const log: RecordedEvent[] = [{ seq: 1, event: { type: "booted", generation: 1 } }];
  if (options.vectorAnchorWallMs !== undefined) {
    log.push({
      seq: 2,
      event: {
        type: "clock_anchored",
        anchor: { generation: 1, clock_ms: 10, wall_ms: options.vectorAnchorWallMs },
      },
    });
  }
  const session = {
    session_id: "claude-code.alice",
    ...(options.expectedContactWallMs === undefined ? {} : { last_contact_wall_ms: options.expectedContactWallMs }),
    workspace_id: "app",
    generation: 1,
  };
  const nextSeq = log.length + 1;
  return {
    log,
    steps: [
      {
        request: { request_id: "r-1", command: { op: "workspace_register", workspace_id: "app", root: "/work/app" } },
        reply: { type: "workspace", workspace: { workspace_id: "app", root: "/work/app" } },
        log: [{ seq: nextSeq, event: { type: "workspace_registered", workspace: { workspace_id: "app", root: "/work/app" } } }],
      },
      {
        request: { request_id: "r-2", command: { op: "session_register", session_id: "claude-code.alice", workspace_id: "app" } },
        reply: { type: "session", session },
        log: [{ seq: nextSeq + 1, event: { type: "session_registered", session } }],
      },
    ],
  };
}

test("replayVector checks session last_contact_wall_ms against the boot and vector clock anchors", async () => {
  const anchor = 1_795_000_000_000;
  const unanchored = sessionVector({});
  await replayVector(
    sessionClient({ bootAnchorWallMs: anchor, replyContactWallMs: anchor + 25, logContactWallMs: anchor + 25 }),
    unanchored,
    "/tmp/root",
    "anchored-coordinator",
  );
  await assert.rejects(
    replayVector(sessionClient({ bootAnchorWallMs: anchor, logContactWallMs: anchor + 25 }), unanchored, "/tmp/root", "missing-reply"),
    assert.AssertionError,
  );
  await assert.rejects(
    replayVector(sessionClient({ bootAnchorWallMs: anchor, replyContactWallMs: anchor + 25 }), unanchored, "/tmp/root", "missing-log"),
    assert.AssertionError,
  );
  await assert.rejects(
    replayVector(
      sessionClient({ bootAnchorWallMs: anchor, replyContactWallMs: anchor - 1, logContactWallMs: anchor - 1 }),
      unanchored,
      "/tmp/root",
      "before-anchor",
    ),
    assert.AssertionError,
  );
  await replayVector(sessionClient({}), unanchored, "/tmp/root", "unanchored-coordinator");
  await assert.rejects(
    replayVector(sessionClient({ replyContactWallMs: anchor + 25 }), unanchored, "/tmp/root", "unanchored-extra-reply"),
    assert.AssertionError,
  );
  await assert.rejects(
    replayVector(sessionClient({ logContactWallMs: anchor + 25 }), unanchored, "/tmp/root", "unanchored-extra-log"),
    assert.AssertionError,
  );
  const anchoredExpecting = sessionVector({ vectorAnchorWallMs: anchor, expectedContactWallMs: anchor + 10 });
  await replayVector(
    sessionClient({ bootAnchorWallMs: anchor, replyContactWallMs: anchor + 25, logContactWallMs: anchor + 25 }),
    anchoredExpecting,
    "/tmp/root",
    "anchored-both",
  );
  await assert.rejects(
    replayVector(sessionClient({ bootAnchorWallMs: anchor, logContactWallMs: anchor + 25 }), anchoredExpecting, "/tmp/root", "anchored-missing-reply"),
    assert.AssertionError,
  );
  await assert.rejects(
    replayVector(sessionClient({}), anchoredExpecting, "/tmp/root", "unanchored-vs-anchored-omitted"),
    assert.AssertionError,
  );
  await assert.rejects(
    replayVector(
      sessionClient({ replyContactWallMs: anchor + 25, logContactWallMs: anchor + 25 }),
      anchoredExpecting,
      "/tmp/root",
      "unanchored-vs-anchored-added",
    ),
    assert.AssertionError,
  );
  const anchoredOmitting = sessionVector({ vectorAnchorWallMs: anchor });
  await assert.rejects(
    replayVector(
      sessionClient({ bootAnchorWallMs: anchor, replyContactWallMs: anchor + 25, logContactWallMs: anchor + 25 }),
      anchoredOmitting,
      "/tmp/root",
      "anchored-unexpected-contact",
    ),
    assert.AssertionError,
  );
});

for (const name of names) {
  test(`${name} replays through the client against a running coordinator`, async () => {
    const vector: Vector = JSON.parse(readFileSync(new URL(name, vectors), "utf8"));
    const coordinator = await startCoordinator({ LANGSPAN_TEST_INDEX_FILES_PER_PASS: "0" });
    try {
      const client = connect(coordinator.stateDir);
      await replayVector(client, vector, coordinator.root, name);
    } finally {
      await coordinator.stop();
    }
  });
}
