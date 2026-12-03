// The client against the real coordinator binary over its real socket: what
// these tests verify is the operating system's socket, the owner-only file
// checks and the coordinator's answers, which no in-process test reaches.
// Build the binary first (`cargo build`); LANGSPAN_BIN names another one.

import assert from "node:assert/strict";
import { once } from "node:events";
import { chmod, mkdtemp, readFile, readdir, rm } from "node:fs/promises";
import { createServer } from "node:net";
import type { Server } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, test } from "node:test";

import {
  CAPABILITIES,
  CoordinatorError,
  OPS,
  TransportError,
  connect,
  isKnownCode,
  isKnownOutcome,
} from "../src/node.ts";
import type { Command } from "../src/node.ts";
import { startCoordinator } from "./daemon.ts";
import type { Coordinator } from "./daemon.ts";

const fixtures = new URL("../../../fixtures/", import.meta.url);

let coordinator: Coordinator;
let stateDir = "";
let root = "";

before(async () => {
  coordinator = await startCoordinator();
  ({ stateDir, root } = coordinator);
});

after(() => coordinator.stop());

const rejectsWith = (code: string) => (error: unknown) =>
  error instanceof CoordinatorError && error.code === code && isKnownCode(code);

test("two sessions coordinate one file and a refusal carries the coordinator's code", async () => {
  const client = connect(stateDir);
  await client.request({ op: "workspace_register", workspace_id: "ts-app", root });
  for (const session_id of ["ts.alice", "ts.bob"]) {
    await client.request({ op: "session_register", session_id, workspace_id: "ts-app" });
  }
  const admitted = await client.request({ op: "admit", session_id: "ts.alice", paths: ["src/a.ts"], ttl_ms: 60_000 });
  assert.ok(admitted.type === "admitted", admitted.type);
  const lease = admitted.lease.lease_id;
  assert.equal(admitted.lease.status, "active");
  const refused = await client.request({ op: "admit", session_id: "ts.bob", paths: ["src/a.ts"], ttl_ms: 60_000 });
  assert.ok(refused.type === "conflict", refused.type);
  assert.deepEqual(
    refused.holders.map((holder) => [holder.session_id, holder.lease_id, holder.paths]),
    [["ts.alice", lease, ["src/a.ts"]]],
  );
  await assert.rejects(
    client.request({ op: "complete", session_id: "ts.bob", lease_id: lease }),
    rejectsWith("not_holder"),
  );
  await client.request({ op: "complete", session_id: "ts.alice", lease_id: lease });
  await assert.rejects(
    client.request({ op: "session_register", session_id: "ts.carol", workspace_id: "nowhere" }),
    rejectsWith("workspace_not_found"),
  );
});

test("a retry under the same request ID replays the recorded outcome", async () => {
  const client = connect(stateDir);
  const intent: Command = { op: "intent_set", session_id: "ts.alice", paths: ["src/b.ts"], summary: "Split the parser" };
  const first = await client.send(intent, { requestId: "ts-retry-1" });
  const again = await client.send(intent, { requestId: "ts-retry-1" });
  assert.equal(first.replayed, false);
  assert.equal(again.replayed, true);
  assert.deepEqual(again.outcome, first.outcome);
});

test("a brief keeps a message pending until the client confirms its output", async () => {
  const client = connect(stateDir);
  const workspace_id = "ts-app";
  const session_id = "ts.receipt";
  await client.request({ op: "workspace_register", workspace_id, root });
  await client.request({ op: "session_register", session_id, workspace_id });
  const message = await client.send({ op: "send_message", workspace_id, from: null, to: session_id, text: "deliver me", paths: [] });
  const message_id = message.request_id;
  const offer = await client.send({ op: "brief", session_id, deliver: true, max_peers: 4, confirm_messages: true });
  assert.ok(offer.outcome.type === "briefing");
  const offered = offer.outcome.briefing.messages;
  assert.ok(Array.isArray(offered) && offered.some((m) => m.message_id === message_id));
  const status = () => client.request({ op: "message_status", workspace_id, message_id });
  const before = await status();
  assert.ok(before.type === "message_status" && before.status.state === "pending");
  const confirmed = await client.request({ op: "confirm_message_output", session_id, brief_id: offer.request_id, message_ids: [message_id] });
  assert.deepEqual(confirmed, { type: "message_output_confirmed", session_id, confirmed: 1 });
  const after = await status();
  assert.ok(after.type === "message_status" && after.status.state === "done");
});

test("every command of the golden vectors is answered through the client", async () => {
  const client = connect(stateDir);
  const names = (await readdir(fixtures)).filter((name) => name.endsWith("-command-v10.json"));
  const commands: Command[] = await Promise.all(
    names.map(async (name) => JSON.parse(await readFile(new URL(name, fixtures), "utf8")).command),
  );
  assert.deepEqual(commands.map((command) => command.op).sort(), [...OPS]);
  for (const command of commands) {
    try {
      const outcome = await client.request(command);
      assert.ok(isKnownOutcome(outcome), `${command.op}: unknown outcome ${outcome.type}`);
    } catch (error) {
      assert.ok(error instanceof CoordinatorError, `${command.op}: ${error}`);
      assert.ok(isKnownCode(error.code), `${command.op}: unknown code ${error.code}`);
    }
  }
});

test("the event log reads in pages after a sequence number", async () => {
  const client = connect(stateDir);
  const first = await client.request({ op: "events", after: 0, limit: 3 });
  assert.ok(first.type === "events", first.type);
  assert.deepEqual(first.events.map((recorded) => recorded.seq), [1, 2, 3]);
  assert.equal(first.events[0]!.event.type, "booted");
  const next = await client.request({ op: "events", after: 3, limit: 1 });
  assert.ok(next.type === "events", next.type);
  assert.deepEqual(next.events.map((recorded) => recorded.seq), [4]);
});

test("the coordinator says which named capabilities it grants", async () => {
  const later = connect(stateDir, { capabilities: [...CAPABILITIES, "from_a_later_build"] });
  const response = await later.send({ op: "version" });
  assert.deepEqual(response.capabilities, [...CAPABILITIES]);
  assert.equal((await connect(stateDir).send({ op: "version" })).capabilities, undefined);
});

test("a field the coordinator does not define is refused with its code", async () => {
  const command = { op: "status", extra: true } as unknown as Command;
  await assert.rejects(connect(stateDir).request(command), rejectsWith("invalid_request"));
});

test("a state directory open to others is refused before connecting", async () => {
  await chmod(stateDir, 0o755);
  try {
    await assert.rejects(
      connect(stateDir).request({ op: "status" }),
      /must belong to the current user and be owner-only/,
    );
  } finally {
    await chmod(stateDir, 0o700);
  }
  await connect(stateDir).request({ op: "status" });
});

/** A peer on an owner-only socket that answers as `answer` says, which no coordinator does. */
async function fakePeer(answer: (socket: import("node:net").Socket) => void): Promise<{ dir: string; server: Server }> {
  const dir = await mkdtemp(join(tmpdir(), "langspan-ts-peer-"));
  const server = createServer(answer);
  server.listen(join(dir, "daemon.sock"));
  await once(server, "listening");
  await chmod(join(dir, "daemon.sock"), 0o600);
  return { dir, server };
}

async function closePeer({ dir, server }: { dir: string; server: Server }) {
  server.close();
  await rm(dir, { recursive: true, force: true });
}

test("an answer over the frame limit is refused", async () => {
  const peer = await fakePeer((socket) => socket.end("x".repeat(70_000)));
  try {
    await assert.rejects(connect(peer.dir).request({ op: "status" }), /the answer exceeds the 64 KiB frame limit/);
  } finally {
    await closePeer(peer);
  }
});

test("a peer that never answers is given up on at the timeout", async () => {
  const held: import("node:net").Socket[] = [];
  const peer = await fakePeer((socket) => held.push(socket));
  try {
    await assert.rejects(
      connect(peer.dir, { timeoutMs: 100 }).request({ op: "status" }),
      /no answer within 100 ms; retry with the same request ID/,
    );
  } finally {
    for (const socket of held) socket.destroy();
    await closePeer(peer);
  }
});

test("a state directory without a coordinator is unavailable", async () => {
  const empty = await mkdtemp(join(tmpdir(), "langspan-ts-none-"));
  try {
    await assert.rejects(
      connect(empty).request({ op: "status" }),
      (error: unknown) =>
        error instanceof TransportError && /coordination unavailable .*start `langspan daemon/.test(error.message),
    );
  } finally {
    await rm(empty, { recursive: true, force: true });
  }
});
