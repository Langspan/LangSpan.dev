// The Node adapter: the coordinator's owner-only Unix socket, one request
// and one answer per connection, as every LangSpan client speaks it.

import { lstat } from "node:fs/promises";
import { createConnection } from "node:net";
import { join } from "node:path";

import { Client, MAX_FRAME_BYTES, TransportError } from "./protocol.ts";
import type { ClientOptions, Transport } from "./protocol.ts";

export * from "./protocol.ts";

/** The longest one exchange waits, connect to answer, unless told otherwise. */
export const DEFAULT_TIMEOUT_MS = 5_000;

export interface SocketOptions {
  timeoutMs?: number;
}

/** A client of the coordinator whose state directory is `stateDir`. */
export function connect(stateDir: string, options: ClientOptions & SocketOptions = {}): Client {
  return new Client(unixSocket(stateDir, options), options);
}

/**
 * The transport to `STATE_DIR/daemon.sock`. Before each connection it checks
 * that the directory and the socket belong to this user and are closed to
 * everyone else, as the coordinator keeps them, and refuses otherwise.
 */
export function unixSocket(stateDir: string, options: SocketOptions = {}): Transport {
  const socket = join(stateDir, "daemon.sock");
  const timeoutMs = options.timeoutMs ?? DEFAULT_TIMEOUT_MS;
  return {
    async exchange(frame: string, signal?: AbortSignal): Promise<string> {
      const deadline = AbortSignal.timeout(timeoutMs);
      const stop = signal ? AbortSignal.any([signal, deadline]) : deadline;
      await checkEndpoint(stateDir, socket);
      return await exchangeOnce(socket, frame, stop, timeoutMs);
    },
  };
}

async function checkEndpoint(stateDir: string, socket: string): Promise<void> {
  const uid = process.getuid?.();
  if (uid === undefined) {
    throw new TransportError("the coordinator's socket needs a Unix system; Windows is not supported yet");
  }
  const unavailable = (why: string) =>
    new TransportError(
      `coordination unavailable at ${socket}: ${why}; start \`langspan daemon --state-dir ${stateDir}\``,
    );
  const [dir, sock] = await Promise.all([lstat(stateDir), lstat(socket)]).catch((error: NodeJS.ErrnoException) => {
    throw unavailable(error.code ?? String(error));
  });
  if (!dir.isDirectory() || !sock.isSocket()) {
    throw unavailable("the state directory must be a directory and daemon.sock a socket, neither a symlink");
  }
  for (const entry of [dir, sock]) {
    if (entry.uid !== uid || (entry.mode & 0o077) !== 0) {
      throw unavailable("the state directory and its socket must belong to the current user and be owner-only");
    }
  }
}

function exchangeOnce(socket: string, frame: string, stop: AbortSignal, timeoutMs: number): Promise<string> {
  return new Promise((resolve, reject) => {
    const chunks: Buffer[] = [];
    let length = 0;
    const connection = createConnection({ path: socket, signal: stop });
    const fail = (why: string, cause?: unknown) => {
      connection.destroy();
      reject(
        new TransportError(`coordination unavailable at ${socket}: ${why}; retry with the same request ID`, { cause }),
      );
    };
    connection.on("connect", () => connection.write(`${frame}\n`));
    connection.on("data", (chunk: Buffer) => {
      const newline = chunk.indexOf(0x0a);
      const end = newline === -1 ? chunk.length : newline + 1;
      chunks.push(chunk.subarray(0, end));
      length += end;
      if (length > MAX_FRAME_BYTES) {
        fail("the answer exceeds the 64 KiB frame limit");
      } else if (newline !== -1) {
        connection.destroy();
        resolve(Buffer.concat(chunks, length - 1).toString("utf8"));
      }
    });
    connection.on("end", () => fail("the coordinator closed the connection before answering"));
    connection.on("error", (error: Error) => {
      const timedOut = stop.reason instanceof DOMException && stop.reason.name === "TimeoutError";
      fail(timedOut ? `no answer within ${timeoutMs} ms` : error.message, error);
    });
  });
}
