// The package as `npm pack` ships it, used the way a project uses a
// dependency: packed, installed into a project of its own, type-checked
// there against the shipped declarations, and run by Node from that
// project's node_modules against a real coordinator. Node does not strip
// types under node_modules, so this is what shows that the built JavaScript,
// the declarations and the `exports` map work. npm, the compiler and the
// coordinator are what it verifies, so it runs them as processes.
//
// It needs the package's dev tools (`npm ci`), which the client's workflow
// installs. Without them it prints a `skipped:` line, or fails when
// LANGSPAN_REQUIRE_TOOLS is set. `npm run test:package` runs it; `npm test`
// does not.

import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { existsSync } from "node:fs";
import { mkdtemp, readdir, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";

import { startCoordinator } from "../daemon.ts";

const run = promisify(execFile);
const packageDir = fileURLToPath(new URL("../../", import.meta.url));
const tsc = join(packageDir, "node_modules/typescript/bin/tsc");

// A project's use of both entry points. The expected error fails the type
// check if the declarations did not resolve and `outcome` is untyped.
const USE = `import { PROTOCOL_VERSION, connect } from "@langspan/client";
import { Client } from "@langspan/client/protocol";
import type { Transport } from "@langspan/client/protocol";

const client: Client = connect(process.argv[2] ?? "");
const outcome = await client.request({ op: "version" });
if (outcome.type !== "version") throw new Error(outcome.type);
const pid: number = outcome.pid;
// @ts-expect-error a version outcome's pid is a number
const wrong: string = outcome.pid;
const forwarding: Transport = { exchange: async (frame) => frame };
const browser = new Client(forwarding) instanceof Client;
console.log(JSON.stringify({ wire: PROTOCOL_VERSION, pid: typeof pid, browser }));
`;

const TSCONFIG = {
  compilerOptions: {
    strict: true,
    noEmit: true,
    module: "nodenext",
    target: "es2023",
    lib: ["es2023"],
    types: ["node"],
    typeRoots: [join(packageDir, "node_modules/@types")],
    skipLibCheck: true,
  },
  files: ["use.ts"],
};

test("the packed client installs into a project and works from its node_modules", async () => {
  if (!existsSync(tsc)) {
    const why = "skipped: the package test needs the client's dev tools; run `npm ci` in clients/typescript";
    assert.ok(!process.env.LANGSPAN_REQUIRE_TOOLS, why);
    console.error(why);
    return;
  }
  const project = await mkdtemp(join(tmpdir(), "langspan-ts-pack-"));
  const coordinator = await startCoordinator();
  try {
    // `prepack` builds dist/ with tsc and copies the repository's LICENSE and NOTICE.
    await run("npm", ["pack", "--pack-destination", project], { cwd: packageDir });
    const tarball = (await readdir(project)).find((name) => name.endsWith(".tgz"));
    assert.ok(tarball, "npm pack wrote no tarball");
    await writeFile(join(project, "package.json"), JSON.stringify({ name: "uses-langspan", private: true, type: "module" }));
    // The client has no dependencies, so the install needs no registry.
    await run("npm", ["install", "--offline", "--ignore-scripts", "--no-audit", "--no-fund", join(project, tarball)], {
      cwd: project,
    });
    const installed = join(project, "node_modules/@langspan/client");
    for (const file of ["LICENSE", "NOTICE", "README.md", "dist/node.js", "dist/node.d.ts", "dist/protocol.js", "dist/protocol.d.ts"]) {
      assert.ok(existsSync(join(installed, file)), `the installed package lacks ${file}`);
    }
    for (const folder of ["src", "test", "node_modules"]) {
      assert.ok(!existsSync(join(installed, folder)), `the installed package holds ${folder}/`);
    }
    await writeFile(join(project, "use.ts"), USE);
    await writeFile(join(project, "tsconfig.json"), JSON.stringify(TSCONFIG));
    await run(process.execPath, [tsc, "-p", project]);
    const used = await run(process.execPath, ["use.ts", coordinator.stateDir], { cwd: project });
    assert.deepEqual(JSON.parse(used.stdout), { wire: 10, pid: "number", browser: true });
  } finally {
    await coordinator.stop();
    await rm(project, { recursive: true, force: true });
    // What `npm pack` built in the package folder.
    await rm(join(packageDir, "dist"), { recursive: true, force: true });
    await rm(join(packageDir, "LICENSE"), { force: true });
    await rm(join(packageDir, "NOTICE"), { force: true });
  }
});
