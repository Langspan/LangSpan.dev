
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

import {
  CAPABILITIES,
  Client,
  CoordinatorError,
  MAX_FRAME_BYTES,
  NOT_YET_AVAILABLE,
  PROTOCOL_VERSION,
  TransportError,
  decodeResponse,
  encodeRequest,
  isSwarmEvent,
} from "../src/protocol.ts";
import type { Event, Request, Transport } from "../src/protocol.ts";

const fixture = (name: string) =>
  readFileSync(new URL(`../../../fixtures/${name}`, import.meta.url), "utf8").trim();

const version: Request = { version: PROTOCOL_VERSION, request_id: "version-1", command: { op: "version" } };

test("observed unadmitted edits distinguish an older daemon from observed zero", async () => {
  for (const [vector, expected] of [["without", undefined], ["with", 0]] as const) {
    const transport: Transport = {
      exchange: async (frame) => {
        assert.ok(JSON.parse(frame).capabilities.includes("observed_unadmitted"));
        return fixture(`capabilities/observed_unadmitted/${vector}.json`);
      },
    };
    const client = new Client(transport, { requestId: () => "read" });
    const outcome = await client.request({ op: "report", workspace_id: "demo", from_ms: 0 });
    assert.equal(outcome.type, "report");
    for (const rows of [outcome.report.hosts, outcome.report.sessions]) {
      const count: number | undefined = rows[0]!.counts.edits_observed_unadmitted;
      assert.equal(count, expected);
    }
  }
});

test("a rebound event identifies the replacement session for attach", () => {
  const event: Event = JSON.parse(fixture("swarm-member-rebound-event-v10.json"));
  assert.equal(isSwarmEvent(event, "swarm_member_exited"), false);
  assert.ok(isSwarmEvent(event, "swarm_member_rebound"));
  const frame = encodeRequest({
    version: PROTOCOL_VERSION,
    request_id: "swarm-rebind-1",
    command: {
      op: "swarm_attach",
      session_id: event.to,
      swarm_id: event.swarm_id,
      member: event.member,
      pane_id: event.pane_id,
    },
    capabilities: ["swarms"],
  });
  assert.deepEqual(JSON.parse(frame), JSON.parse(fixture("swarm-rebind-request-v10.json")));
});

test("set and plan encode a lease only when supplied", () => {
  for (const op of ["intent_set", "intent_plan"] as const) {
    const command = { op, session_id: "s", paths: ["a.rs"], summary: "edit" };
    for (const ttl_ms of [undefined, 1000]) {
      const frame = JSON.parse(encodeRequest({ ...version, command: { ...command, ttl_ms } }));
      assert.equal(frame.command.ttl_ms, ttl_ms);
      assert.equal("ttl_ms" in frame.command, ttl_ms !== undefined);
    }
  }
});

test("the client names every capability the coordinator knows, and none not yet built", () => {
  const answer = JSON.parse(fixture("capabilities/answer.json"));
  assert.deepEqual([...CAPABILITIES], answer.capabilities);
  for (const name of Object.keys(NOT_YET_AVAILABLE)) {
    assert.ok(!(CAPABILITIES as readonly string[]).includes(name), name);
  }
});

test("an answer is read with what it grants and checked against its request", () => {
  const response = decodeResponse(fixture("capabilities/answer.json"), version);
  assert.equal(response.outcome.type, "version");
  assert.deepEqual(response.capabilities, [...CAPABILITIES]);
  assert.throws(
    () => decodeResponse(fixture("capabilities/answer.json"), { ...version, request_id: "other" }),
    (error: unknown) => error instanceof TransportError && /not other; retry with the same request ID/.test(error.message),
  );
});

const unread = JSON.stringify({
  version: 10,
  request_id: "",
  replayed: false,
  generation: 0,
  lease_valid: null,
  outcome: { type: "error", code: "invalid_request", message: "expected a typed request" },
});

test("an error for a frame the coordinator could not read answers any request", () => {
  const { outcome } = decodeResponse(unread, version);
  assert.equal(outcome.type === "error" && outcome.code, "invalid_request");
});

test("an error outcome is thrown with the coordinator's code and the request ID", async () => {
  const transport: Transport = { exchange: async () => unread };
  const client = new Client(transport, { requestId: () => "r-1" });
  await assert.rejects(
    client.request({ op: "status" }),
    (error: unknown) =>
      error instanceof CoordinatorError &&
      error.code === "invalid_request" &&
      error.requestId === "r-1" &&
      error.message.includes("expected a typed request"),
  );
});

test("an answer that is not a protocol response is refused", () => {
  const partial = { version: 10, request_id: "version-1", generation: 1, lease_valid: null, outcome: { type: "status" } };
  const frames = [
    "not json",
    "{}",
    JSON.stringify({ ...partial, replayed: false, outcome: null }),
    JSON.stringify(partial),
    JSON.stringify({ ...partial, replayed: false, outcome: { type: "error", code: 7, message: "" } }),
  ];
  for (const frame of frames) {
    assert.throws(() => decodeResponse(frame, version), TransportError, frame);
  }
});

test("a 64-bit briefing key keeps every digit through decoding, commands and encoding", async () => {
  const key = 1234567890123456789n;
  const told = `{"version":10,"request_id":"r-1","replayed":false,"generation":1,"lease_valid":null,"outcome":{"type":"events","events":[{"seq":1,"event":{"type":"briefing_delivered","session_id":"s","signature":"x","told":[${key},7]}}]}}`;
  const response = decodeResponse(told, { ...version, request_id: "r-1" });
  const outcome = response.outcome as unknown as { events: { event: { told: unknown[] } }[] };
  assert.deepEqual(outcome.events[0]!.event.told, [key, 7]);
  assert.equal(response.generation, 1);

  const frames: string[] = [];
  const transport: Transport = { exchange: async (frame) => (frames.push(frame), unread) };
  const client = new Client(transport, { requestId: () => "r-1" });
  await assert.rejects(client.request({ op: "confirm_told", session_id: "s", keys: [key, 7] }), CoordinatorError);
  assert.match(frames[0]!, /"keys":\[1234567890123456789,7\]/);
});

test("a transport failure carries the request ID to retry with, generated or given", async () => {
  const lost = new Error("connection reset");
  const cases: [Transport, RegExp][] = [
    [{ exchange: async () => Promise.reject(new TransportError("coordination unavailable", { cause: lost })) }, /unavailable/],
    [{ exchange: async () => Promise.reject(lost) }, /connection reset/],
    [{ exchange: async () => "not json" }, /not JSON/],
  ];
  for (const [transport, message] of cases) {
    const client = new Client(transport, { requestId: () => "generated-1" });
    await assert.rejects(
      client.request({ op: "reserve", session_id: "s", key: "issues" }),
      (error: unknown) => error instanceof TransportError && error.requestId === "generated-1" && message.test(error.message),
    );
    await assert.rejects(
      client.request({ op: "status" }, { requestId: "given-1" }),
      (error: unknown) => error instanceof TransportError && error.requestId === "given-1",
    );
  }
});

test("a request over the frame limit is refused before it is sent", () => {
  const empty = { op: "intent_set" as const, session_id: "s", paths: [], summary: "" };
  const room = MAX_FRAME_BYTES - encodeRequest({ ...version, command: empty }).length - 1;
  const fits = { ...version, command: { ...empty, summary: "x".repeat(room) } };
  assert.equal(encodeRequest(fits).length + 1, MAX_FRAME_BYTES);
  fits.command.summary += "x";
  assert.throws(() => encodeRequest(fits), /exceeds the 64 KiB frame limit/);
});
