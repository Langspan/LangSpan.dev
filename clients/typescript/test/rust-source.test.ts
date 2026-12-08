// The client's types against the Rust source they are written from, so a
// change to the coordinator's wire shapes fails here until the client
// follows: every command `Command` decodes, every `Outcome`, the structured
// values both carry, the error codes, the capabilities and the frame limit.
// The rule for each field is `wireField` in test/source.ts. This reads files
// only; it starts no coordinator.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

import {
  CAPABILITIES,
  ERROR_CODES,
  MAX_FRAME_BYTES,
  OPS,
  OUTCOME_TYPES,
  PROTOCOL_VERSION,
} from "../src/protocol.ts";
import { coreSources, rustEnum, rustStruct, tsInterfaces, tsUnions } from "./source.ts";
import type { Shape } from "./source.ts";

const repo = new URL("../../../", import.meta.url);
const src = new URL("../src/", import.meta.url);
const sources = coreSources(repo);
const read = (path: string) => readFileSync(new URL(path, repo), "utf8").replaceAll("\r\n", "\n");

const dir = (name: string) => new URL(`${name}/`, src);
const files = (folder: URL, names: string[]) => names.map((name) => new URL(`${name}.ts`, folder));

/** The interfaces of `files` keyed by the value of their `key` field. */
function byTag(paths: URL[], key: string): Map<string, Shape> {
  const found = new Map<string, Shape>();
  for (const path of paths) {
    for (const [name, shape] of tsInterfaces(path)) {
      const tag = shape.get(key);
      assert.ok(tag, `${name} in ${path.pathname} has no ${key}`);
      shape.delete(key);
      const value = tag.type.slice(1, -1);
      assert.ok(!found.has(value), `${key} ${value} is typed twice`);
      found.set(value, shape);
    }
  }
  return found;
}

function assertSameVariants(what: string, rust: Map<string, Shape>, ts: Map<string, Shape>) {
  assert.deepEqual([...ts.keys()].sort(), [...rust.keys()].sort(), `${what}: the variants differ`);
  for (const [name, shape] of rust) {
    assert.deepEqual(Object.fromEntries(ts.get(name)!), Object.fromEntries(shape), `${what} ${name}`);
  }
}

const COMMAND_FILES = ["sessions", "admission", "remote", "checks", "notes", "scans", "reads", "policy", "graph", "turns"];
const OUTCOME_FILES = ["sessions", "admission", "log", "checks", "notes", "graph"];

test("every command is typed field by field as Command decodes it", () => {
  const wire = rustEnum(sources, /^pub enum Command \{$/);
  assert.ok(wire, "Command not found in crates/langspan-core/src");
  assertSameVariants("command", wire.variants, byTag(files(dir("commands"), COMMAND_FILES), "op"));
  assert.deepEqual([...OPS], [...wire.variants.keys()].sort());
});

test("every outcome is typed field by field as Outcome encodes it", () => {
  const outcome = rustEnum(sources, /^pub enum Outcome \{$/);
  assert.ok(outcome, "Outcome not found in crates/langspan-core/src");
  assertSameVariants("outcome", outcome.variants, byTag(files(dir("outcomes"), OUTCOME_FILES), "type"));
  assert.deepEqual([...OUTCOME_TYPES], [...outcome.variants.keys()].sort());
});

test("swarm lifecycle events are typed as Event records them", () => {
  const events = rustEnum(sources, /^pub enum Event \{$/)!;
  const tags = ["swarm_join_observed", "swarm_member_requested", "swarm_member_unstarted", "swarm_member_rebound", "swarm_member_exited", "swarm_pane_closed", "swarm_ended"];
  const expected = new Map(tags.map((tag) => [tag, events.variants.get(tag)!]));
  assertSameVariants("event", expected, byTag(files(src, ["events"]), "type"));
});

test("every structured value is typed as its Rust type of the same name", () => {
  for (const file of files(src, ["values", "records"])) {
    for (const [name, shape] of tsInterfaces(file)) {
      const rust = rustStruct(sources, name);
      assert.ok(rust, `${name}: no pub struct ${name} in crates/langspan-core/src`);
      assert.deepEqual(Object.fromEntries(shape), Object.fromEntries(rust), name);
    }
    for (const [name, union] of tsUnions(file)) {
      const rust = rustEnum(sources, new RegExp(`^pub(?:\\(crate\\))? enum ${name} \\{$`));
      assert.ok(rust, `${name}: no pub enum ${name} in crates/langspan-core/src`);
      if (union.names) {
        assert.deepEqual(union.names, [...rust.variants.keys()], name);
      } else {
        assertSameVariants(name, rust.variants, union.variants!);
      }
    }
  }
});

test("the error codes are the ones ErrorCode writes", () => {
  const rust = [...read("crates/langspan-core/src/error_code.rs").matchAll(/^ {4}[A-Z]\w* = "(\w+)",$/gm)].map(
    (m) => m[1],
  );
  assert.deepEqual([...ERROR_CODES], rust);
  const golden = read("crates/langspan-core/tests/golden/error_codes.txt").split("\n").filter(Boolean);
  assert.deepEqual([...ERROR_CODES], golden);
});

test("the version, frame limit and capabilities are the coordinator's", () => {
  const protocol = read("src/protocol.rs");
  const current = /^pub const PROTOCOL_VERSION: u16 = PROTOCOL_VERSION_(\d+);$/m.exec(protocol);
  assert.equal(PROTOCOL_VERSION, Number(current?.[1]));
  const frame = /^pub const MAX_FRAME_BYTES: usize = ([\d_]+);$/m.exec(protocol)?.[1]?.replaceAll("_", "");
  assert.equal(MAX_FRAME_BYTES, Number(frame));
  const start = protocol.indexOf("pub const CAPABILITIES");
  const table = protocol.slice(start, protocol.indexOf("];", start));
  assert.deepEqual([...CAPABILITIES], [...table.matchAll(/^ {4}\("(\w+)", /gm)].map((m) => m[1]));
});
