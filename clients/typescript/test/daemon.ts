
import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

import { TransportError, connect } from "../src/node.ts";

const repo = new URL("../../../", import.meta.url);
const bin = process.env.LANGSPAN_BIN ?? fileURLToPath(new URL("target/debug/langspan", repo));

export interface Coordinator {
  stateDir: string;
  root: string;
  stop(): Promise<void>;
}

export async function startCoordinator(env: NodeJS.ProcessEnv = {}): Promise<Coordinator> {
  const stateDir = await mkdtemp(join(tmpdir(), "langspan-ts-"));
  const root = await mkdtemp(join(tmpdir(), "langspan-ts-root-"));
  const daemon = spawn(bin, ["daemon", "--state-dir", stateDir], {
    env: { ...process.env, ...env, LANGSPAN_AUTOSTART: "off" },
    stdio: "ignore",
  });
  const stop = async () => {
    if (daemon.exitCode === null) {
      daemon.kill();
      await once(daemon, "exit");
    }
    await rm(stateDir, { recursive: true, force: true });
    await rm(root, { recursive: true, force: true });
  };
  const client = connect(stateDir);
  // As long as the process runs (issue #887): on a busy machine a start can
  // take far longer than any fixed margin, and no test here checks how long.
  // Five minutes only guards against a coordinator that never answers.
  const deadline = Date.now() + 300_000;
  for (;;) {
    try {
      await client.request({ op: "status" });
      return { stateDir, root, stop };
    } catch (error) {
      if (
        !(error instanceof TransportError) ||
        Date.now() > deadline ||
        daemon.exitCode !== null ||
        process.getuid === undefined
      ) {
        await stop();
        throw error;
      }
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
  }
}
