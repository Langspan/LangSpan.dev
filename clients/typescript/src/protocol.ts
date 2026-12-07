// The transport-agnostic part of the client: frames, requests, answers and
// errors. It imports nothing from Node, so a browser build can use it behind
// an embedder's bridge (ADR 0043, "Clients").

import type { Command } from "./commands/index.ts";
import { CoordinatorError, TransportError } from "./errors.ts";
import type { ErrorOutcome, Outcome } from "./outcomes/index.ts";

export * from "./commands/index.ts";
export * from "./errors.ts";
export * from "./events.ts";
export * from "./outcomes/index.ts";
export type * from "./records.ts";
export type * from "./values.ts";

/** The wire version this client speaks (ADR 0037). */
export const PROTOCOL_VERSION = 10;

/** The largest frame, newline included, either side sends or reads. */
export const MAX_FRAME_BYTES = 65_536;

/**
 * The capabilities this client names, so the coordinator grants each one it
 * knows. Pinned to `src/protocol.rs` and `fixtures/capabilities/answer.json`
 * by the tests.
 */
export const CAPABILITIES = [
  "anchored_notes",
  "briefing_memory",
  "briefing_outcomes",
  "build_errors",
  "chained_events",
  "checkout_clock",
  "collision_resolve",
  "collisions",
  "composition_table",
  "confirmed_briefings",
  "delta_briefings",
  "git_trouble",
  "inflight_output",
  "inflight_partial",
  "intent_contracts",
  "intent_frames",
  "intent_overlaps",
  "interface_calls",
  "interface_held",
  "interface_notices",
  "landing_held",
  "landing_rewrites",
  "message_paths",
  "notice_recipients",
  "observed_unadmitted",
  "opaque_events",
  "outline_reads",
  "output_receipts",
  "place_told",
  "push_messages",
  "recap_since",
  "refusal_outcomes",
  "refused_roots",
  "remote_messages",
  "rename_held",
  "rename_holds",
  "renames",
  "reservations",
  "same_task",
  "sender_source",
  "session_limits",
  "session_resume",
  "standing_decisions",
  "subscriptions",
  "swarm_add",
  "swarm_end",
  "swarm_observations",
  "swarm_pane_watcher",
  "swarm_wait_source",
  "swarms",
  "symbol_findings",
  "task_ledger",
  "tolerant_responses",
  "trails",
  "unreadable_waits",
  "usage",
  "versioned_keys",
  "wake",
  "withheld_events",
  "worked_examples",
] as const;

/**
 * What the coordinator serves and this client does not speak yet (ADR 0043,
 * "Transport"). The client names the `subscriptions` capability, which
 * changes no answer to a request, and has no call or type for its frames.
 */
export const NOT_YET_AVAILABLE = {
  subscribe: "#628: a held connection, `subscribe` and its `subscribed`, `event` and `resync` frames",
  loopback_websocket: "#653: a `Transport` over the coordinator's opt-in loopback WebSocket",
} as const;

export interface Request {
  version: number;
  request_id: string;
  command: Command;
  capabilities?: readonly string[];
}

/**
 * The fields a page entry or a subscription frame adds for a client that
 * names `chained_events` (docs/protocol "The chain"): `digest` is SHA-256
 * of `prev_digest` and `stored`, the event's JSON exactly as hashed. Both
 * digests are absent on an event not chained yet, and `stored` on one the
 * coordinator shows redacted. Read an entry as `RecordedEvent & EventLink`.
 */
export interface EventLink {
  digest?: string;
  prev_digest?: string;
  stored?: string;
}

export interface Response {
  version: number;
  request_id: string;
  replayed: boolean;
  generation: number;
  lease_valid: boolean | null;
  /**
   * Typed by `type`. A newer coordinator can send a `type` this client
   * doesn't know; `isKnownOutcome` checks before you rely on its fields.
   */
  outcome: Outcome;
  /** Present when the request named a capability the coordinator lacks. */
  capabilities?: string[];
  /** Events of a page left out because this client can't read their type. */
  withheld?: number;
}

/** A response whose outcome is not an error: the client throws those. */
export type Answer = Response & { outcome: Exclude<Outcome, ErrorOutcome> };

/**
 * Carries one request frame and returns its one answer frame, both as text
 * without the trailing newline. The Node adapter speaks the Unix socket; a
 * browser embedder supplies one that forwards frames to a local host.
 *
 * Not yet available here (`NOT_YET_AVAILABLE`): subscriptions (#628) and the
 * loopback WebSocket (#653), which the coordinator serves. A subscription
 * keeps its connection open after the answer, so it will be a second,
 * streaming method beside `exchange`; the WebSocket will be another
 * `Transport` carrying the same frames. docs/protocol/README.md,
 * "Subscriptions", specifies the frames.
 */
export interface Transport {
  exchange(frame: string, signal?: AbortSignal): Promise<string>;
}

const encoder = new TextEncoder();

// JSON's source-text access (ES2026; Node 21 and later), which the es2023
// lib this package checks against doesn't declare.
const lossless = JSON as unknown as {
  rawJSON(text: string): unknown;
  parse(text: string, reviver: (key: string, value: unknown, context: { source?: string }) => unknown): unknown;
};

/** The request as one frame, or a TransportError when it exceeds the limit. */
export function encodeRequest(request: Request): string {
  // A `bigint` (a `U64` above 2^53) is written as its exact digits.
  const frame = JSON.stringify(request, (_, value: unknown) =>
    typeof value === "bigint" ? lossless.rawJSON(value.toString()) : value,
  );
  if (encoder.encode(frame).length + 1 > MAX_FRAME_BYTES) {
    throw new TransportError(
      `request ${request.request_id} exceeds the 64 KiB frame limit; send fewer paths or shorter text`,
      { requestId: request.request_id },
    );
  }
  return frame;
}

/**
 * Parses an answer frame and checks it answers `request`. An integer above
 * `Number.MAX_SAFE_INTEGER`, such as a briefing item's 64-bit key, is read
 * as a `bigint` with every digit; every other number stays a `number`.
 */
export function decodeResponse(frame: string, request: Request): Response {
  const requestId = request.request_id;
  let value: unknown;
  try {
    value = lossless.parse(frame, (_, parsed, { source }) =>
      typeof parsed === "number" && !Number.isSafeInteger(parsed) && source && /^-?\d+$/.test(source)
        ? BigInt(source)
        : parsed,
    );
  } catch (cause) {
    throw new TransportError(
      "the coordinator's answer is not JSON; check that the socket belongs to a LangSpan coordinator",
      { cause, requestId },
    );
  }
  if (!isResponse(value)) {
    throw new TransportError(
      "the coordinator's answer is not a protocol response; check that the coordinator speaks wire version 10",
      { requestId },
    );
  }
  // A coordinator answers a frame it could not read without the request ID,
  // as an error: nothing took effect, and the error is the answer.
  const unread = value.request_id === "" && value.outcome.type === "error";
  if (value.request_id !== request.request_id && !unread) {
    throw new TransportError(
      `the answer is for request ${JSON.stringify(value.request_id)}, not ${requestId}; retry with the same request ID`,
      { requestId },
    );
  }
  return value;
}

function isResponse(value: unknown): value is Response {
  if (typeof value !== "object" || value === null) return false;
  const v = value as Record<string, unknown>;
  const outcome = v.outcome as Record<string, unknown> | null | undefined;
  return (
    typeof v.version === "number" &&
    typeof v.request_id === "string" &&
    typeof v.replayed === "boolean" &&
    typeof v.generation === "number" &&
    typeof outcome === "object" &&
    outcome !== null &&
    typeof outcome.type === "string" &&
    (outcome.type !== "error" || (typeof outcome.code === "string" && typeof outcome.message === "string"))
  );
}

export interface ClientOptions {
  /** Capabilities to name; every one this client knows by default. */
  capabilities?: readonly string[];
  /** Makes request IDs; random UUIDs by default. */
  requestId?: () => string;
}

export interface SendOptions {
  /** The ID of an earlier request to retry: the coordinator replays its outcome. */
  requestId?: string;
  signal?: AbortSignal;
}

/** Sends typed commands over a transport and returns their outcomes. */
export class Client {
  readonly #transport: Transport;
  readonly #capabilities: readonly string[];
  readonly #requestId: () => string;

  constructor(transport: Transport, options: ClientOptions = {}) {
    this.#transport = transport;
    this.#capabilities = options.capabilities ?? CAPABILITIES;
    this.#requestId = options.requestId ?? (() => globalThis.crypto.randomUUID());
  }

  /**
   * Sends `command` and returns the whole response. Throws CoordinatorError
   * when the coordinator answers with an error, and TransportError when it
   * cannot be reached or answers out of protocol. Either error's `requestId`
   * is the ID to retry with, generated or given.
   */
  async send(command: Command, options: SendOptions = {}): Promise<Answer> {
    const request: Request = {
      version: PROTOCOL_VERSION,
      request_id: options.requestId ?? this.#requestId(),
      command,
      capabilities: this.#capabilities,
    };
    const encoded = encodeRequest(request);
    let frame: string;
    try {
      frame = await this.#transport.exchange(encoded, options.signal);
    } catch (cause) {
      // The coordinator may have recorded the request: say which ID it had.
      const message = cause instanceof Error ? cause.message : String(cause);
      throw new TransportError(message, { cause, requestId: request.request_id });
    }
    const response = decodeResponse(frame, request);
    const { outcome } = response;
    if (outcome.type === "error") {
      throw new CoordinatorError(outcome.code, outcome.message, request.request_id);
    }
    return response as Answer;
  }

  /** Sends `command` and returns its outcome alone. */
  async request(command: Command, options: SendOptions = {}): Promise<Answer["outcome"]> {
    return (await this.send(command, options)).outcome;
  }
}
