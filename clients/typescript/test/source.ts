// Lexical readers for the two sides of test/rust-source.test.ts: the Rust
// types of `crates/langspan-core` and this client's TypeScript types. Both
// are exact only for formatted source (rustfmt; one field per line here),
// which is all they read.

import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

/** One field as the wire sees it: optional, and its type in TypeScript. */
export interface WireField {
  optional: boolean;
  type: string;
}

export type Shape = Map<string, WireField>;

const PRIMITIVES: Record<string, string> = {
  String: "string",
  SessionId: "string",
  WorkspaceId: "string",
  bool: "boolean",
  u8: "number",
  u16: "number",
  u32: "number",
  u64: "number",
  i32: "number",
  i64: "number",
  usize: "number",
};

/** A Rust field type in TypeScript: `Vec<T>` is `T[]`; `Option` and `Box` unwrap. */
export function tsType(rust: string): string {
  const map = /^BTreeMap<String, (.+)>$/.exec(rust.trim());
  if (map) return `Record<string, ${tsType(map[1]!)}>`;
  const generic = /^(Option|Box|Vec)<(.*)>$/.exec(rust.trim());
  if (generic) {
    const inner = tsType(generic[2]!);
    return generic[1] === "Vec" ? `${inner}[]` : inner;
  }
  const name = rust.trim().replace(/^crate::/, "");
  return PRIMITIVES[name] ?? name;
}

/**
 * The rule this client types by: a field is optional when serde defaults
 * it or skips it, and takes `null` when it is an `Option` written as null.
 */
export function wireField(rustType: string, attributes: string, structDefault = false): WireField {
  const skipped = attributes.includes("skip_serializing_if");
  const optional = structDefault || skipped || /\bdefault\b/.test(attributes);
  const nullable = rustType.startsWith("Option<") && !skipped;
  return { optional, type: tsType(rustType) + (nullable ? " | null" : "") };
}

export const snake = (name: string) => name.replace(/(?<!^)([A-Z])/g, "_$1").toLowerCase();

function rustFiles(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) =>
    entry.isDirectory()
      ? rustFiles(join(dir, entry.name))
      : entry.name.endsWith(".rs")
        ? [join(dir, entry.name)]
        : [],
  );
}

/** The Rust source of `crates/langspan-core/src`, file by file. */
export function coreSources(repo: URL): string[] {
  return rustFiles(fileURLToPath(new URL("crates/langspan-core/src", repo))).map((file) =>
    readFileSync(file, "utf8").replaceAll("\r\n", "\n"),
  );
}

/** The body of the item whose header line matches `header`, or undefined. */
function body(sources: string[], header: RegExp): { attributes: string; lines: string[] } | undefined {
  for (const source of sources) {
    const lines = source.split("\n");
    const at = lines.findIndex((line) => header.test(line));
    if (at === -1) continue;
    let start = at;
    while (start > 0 && /^(#|\)|\s+\w+ = |\s+"|\s+(tag|remote|rename_all|deny_unknown_fields))/.test(lines[start - 1]!)) {
      start--;
    }
    const end = lines.findIndex((line, i) => i > at && line.startsWith("}"));
    return { attributes: lines.slice(start, at).join(" "), lines: lines.slice(at + 1, end) };
  }
  return undefined;
}

/**
 * The fields of the fields-and-attributes lines at `indent`, each under its
 * wire name: serde's `rename` when the field has one. An attribute can span
 * several lines.
 */
function fields(lines: string[], indent: string, structDefault: boolean, prefix = ""): Shape {
  const shape: Shape = new Map();
  let attributes = "";
  for (const line of lines) {
    if (line.trim().startsWith("//")) continue;
    const field = new RegExp(`^${indent}${prefix}(\\w+): (.+),$`).exec(line);
    if (!field) {
      attributes += line;
      continue;
    }
    const renamed = /\brename = "(\w+)"/.exec(attributes)?.[1];
    // A field under `#[serde(skip)]` is never on the wire.
    if (!attributes.includes("#[serde(skip)]")) {
      shape.set(renamed ?? field[1]!, wireField(field[2]!, attributes, structDefault));
    }
    attributes = "";
  }
  return shape;
}

/** A Rust `pub struct` by name: its fields on the wire. */
export function rustStruct(sources: string[], name: string): Shape | undefined {
  const item = body(sources, new RegExp(`^pub(?:\\(crate\\))? struct ${name} \\{$`));
  if (!item) return undefined;
  const structDefault = /serde\((.*, )?default\b/.test(item.attributes);
  return fields(item.lines, "    ", structDefault, "pub(?:\\(crate\\))? ");
}

/**
 * A Rust enum by its header: each variant's wire name and fields, or for an
 * enum of unit variants only, its names. `tag` is serde's tag field.
 */
export function rustEnum(
  sources: string[],
  header: RegExp,
): { tag?: string; variants: Map<string, Shape> } | undefined {
  const item = body(sources, header);
  if (!item) return undefined;
  if (!item.attributes.includes('rename_all = "snake_case"')) throw new Error(`${header}: not snake_case`);
  const tag = /tag = "(\w+)"/.exec(item.attributes)?.[1];
  const variants = new Map<string, Shape>();
  let current: string[] | undefined;
  // A variant under `#[serde(skip)]` is never on the wire.
  let skipped = false;
  const skippedNames = new Set<string>();
  for (const line of item.lines) {
    const unit = /^ {4}([A-Z]\w*),$/.exec(line);
    const inline = /^ {4}([A-Z]\w*) \{(.*)\},?$/.exec(line);
    const open = /^ {4}([A-Z]\w*) \{$/.exec(line);
    const variant = (unit ?? inline ?? open)?.[1];
    if (variant && skipped) skippedNames.add(snake(variant));
    if (variant) skipped = false;
    if (!current && line === "    #[serde(skip)]") skipped = true;
    if (unit) variants.set(snake(unit[1]!), new Map());
    else if (inline) {
      const parts = inline[2]!.split(",").map((part) => part.trim()).filter(Boolean);
      variants.set(snake(inline[1]!), fields(parts.map((part) => `${part},`), "", false));
    } else if (open) {
      current = [];
      variants.set(snake(open[1]!), new Map());
    } else if (/^ {4}\},?$/.test(line) && current) {
      const name = [...variants.keys()].at(-1)!;
      variants.set(name, fields(current, " ".repeat(8), false));
      current = undefined;
    } else if (current) current.push(line);
  }
  for (const name of skippedNames) variants.delete(name);
  return { tag, variants };
}

/** This client's `export interface` declarations in `file`, by name. */
export function tsInterfaces(file: URL): Map<string, Shape> {
  const source = readFileSync(file, "utf8").replaceAll("\r\n", "\n");
  const found = new Map<string, Shape>();
  for (const [, name, text] of source.matchAll(/^export interface (\w+) \{\n([\s\S]*?)^\}/gm)) {
    const lines = text!.split("\n").map((line) => line.replace(/^ {2}/, ""));
    found.set(name!, tsFields(lines.filter((line) => !line.startsWith(" "))));
  }
  return found;
}

function tsFields(parts: string[]): Shape {
  const shape: Shape = new Map();
  for (const part of parts) {
    const field = /^(\w+)(\??): (.+?);?$/.exec(part.trim());
    // `U64` is a `u64` read without rounding: still the Rust `u64`.
    if (field) shape.set(field[1]!, { optional: field[2] === "?", type: field[3]!.replace(/\bU64\b/g, "number") });
  }
  return shape;
}

type Union = { names?: string[]; variants?: Map<string, Shape> };

/**
 * This client's `export type X = ...` unions in `file`: a union of string
 * literals as names, or of object literals whose first field is a tag, as
 * their fields by the tag's value. Other aliases are left out.
 */
export function tsUnions(file: URL): Map<string, Union> {
  const source = readFileSync(file, "utf8").replaceAll("\r\n", "\n");
  const found = new Map<string, Union>();
  for (const [, name, text] of source.matchAll(/^export type (\w+) =([\s\S]*?);$/gm)) {
    const members = text!.split(/\s*\|\s*(?![^{]*\})/).map((member) => member.trim()).filter(Boolean);
    if (members.every((member) => /^"\w+"$/.test(member))) {
      found.set(name!, { names: members.map((member) => member.slice(1, -1)) });
    } else if (members.every((member) => /^\{ \w+: "\w+"/.test(member))) {
      const variants = new Map<string, Shape>();
      for (const member of members) {
        const shape = tsFields(member.slice(1, -1).split(";"));
        const [tag, value] = [...shape].find(([, field]) => /^"\w+"$/.test(field.type))!;
        shape.delete(tag);
        variants.set(value.type.slice(1, -1), shape);
      }
      found.set(name!, { variants });
    }
  }
  return found;
}
