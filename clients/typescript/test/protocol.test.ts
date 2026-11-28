// The transport-agnostic part, in process against the golden vectors: no
// coordinator, socket or child process.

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
} from "../src/protocol.ts";
import type { Request, Transport } from "../src/protocol.ts";

const fixture = (name: string) =>
  readFileSync(new URL(`../../../fixtures/${name}`, import.meta.url), "utf8").trim();

const version: Request = { version: PROTOCOL_VERSION, request_id: "version-1", command: { op: "version" } };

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
  // An in-memory transport: this checks the client's mapping, not a socket.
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

test("a request over the frame limit is refused before it is sent", () => {
  const empty = { op: "intent_set" as const, session_id: "s", paths: [], summary: "" };
  const room = MAX_FRAME_BYTES - encodeRequest({ ...version, command: empty }).length - 1;
  const fits = { ...version, command: { ...empty, summary: "x".repeat(room) } };
  assert.equal(encodeRequest(fits).length + 1, MAX_FRAME_BYTES);
  fits.command.summary += "x";
  assert.throws(() => encodeRequest(fits), /exceeds the 64 KiB frame limit/);
});
