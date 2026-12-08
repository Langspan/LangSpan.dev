// The Replay view's render test (issue #495), run by tests/live_view.rs. It
// loads the page's own model and renderer (src/dashboard/dashboard-replay.js and
// src/dashboard/dashboard-replay-view.js) and draws two run records into a small
// element tree that stands in for the browser's (node ships no DOM and the
// page takes no runtime dependency). The tree keeps what the page's helpers
// set, so the test can read every drawn text and see that a record's text
// is only ever text: the renderer has no way to parse markup.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

class Node {
  constructor(tag) { this.tag = tag; this.className = ""; this.kids = []; this.own = ""; this.hidden = false; }
  set textContent(v) { this.own = String(v); }
  appendChild(child) { this.kids.push(child); return child; }
  replaceChildren() { this.kids = []; this.own = ""; }
  get text() { return [this.own, ...this.kids.map((k) => k.text)].join(" "); }
}
const ids = { "replay-body": new Node("div"), "view-replay": new Node("button") };
globalThis.document = { createElement: (tag) => new Node(tag), createTextNode: (t) => { const n = new Node("#text"); n.own = t; return n; } };
globalThis.byId = (id) => ids[id];
globalThis.str = (v) => (typeof v === "string" ? v : v === null || v === undefined ? "" : String(v));
globalThis.token = "t";
globalThis.el = (tag, className, text) => {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined && text !== null) node.textContent = String(text);
  return node;
};
globalThis.add = (parent, ...children) => {
  for (const child of children) {
    if (child === null || child === undefined || child === false) continue;
    parent.appendChild(typeof child === "string" ? document.createTextNode(child) : child);
  }
  return parent;
};
const source = (f) => readFileSync(new URL(f, import.meta.url), "utf8");
vm.runInThisContext(source("../src/dashboard/dashboard-replay.js"));
// The page's script keeps `const`s in one scope; evaluate them the same way.
vm.runInThisContext(source("../src/dashboard/dashboard-replay-view.js") + "\nglobalThis.__replay = { replayView, renderReplay, startReplay };");
const { replayView, renderReplay, startReplay } = globalThis.__replay;

const record = (arm, extra = {}) => ({
  schema_version: 10, record_type: "coordination_run", arm, family: "discovered_change", sessions: 2, seed: 3,
  agent: "claude-code", dry_run: false, status: "succeeded", started_at: "2026-11-29T08:15:00Z",
  versions: { agent_cli: "2.1.332", requested_model: null, models: ["claude-opus-5-5"] },
  integrated_tests: "failed",
  stale_callers: { status: "reported", writes_admitted: 2, stale_files: 2, unfixed: 0, fixed_after_s: 41.25, items: [
    { session: 2, path: "<img src=x onerror=alert(1)>.py", after_s: 12, kind: "stale_write" },
  ] },
  refusals: { status: "not_applicable", count: null, items: [] },
  ...extra,
});
const langspan = (extra = {}) => record("langspan", {
  integrated_tests: "passed",
  stale_callers: { status: "reported", writes_admitted: 0, stale_files: 0, unfixed: 0, fixed_after_s: null, items: [] },
  refusals: { status: "reported", count: 1, items: [{ seq: 9, session: 2, kind: "stale_base", paths: ["shelf/gone.py"], followed_by: "admitted_later" }] },
  ...extra,
});
const draw = (worktrees, ls) => {
  replayView.failure = "";
  replayView.model = Replay().model({ worktrees, langspan: ls });
  renderReplay();
  return ids["replay-body"];
};
const Replay = () => globalThis.LangSpanReplay;

test("a real pair draws both columns with the oracle's figures and the hold", () => {
  const body = draw(record("worktrees"), langspan());
  const text = body.text;
  for (const want of ["Worktrees only", "With LangSpan", "2026-11-29", "Claude Code 2.1.332", "claude-opus-5-5", "1 run", "Where LangSpan steps in", "stale base on shelf/gone.py", "41.3 s"]) {
    assert.ok(text.includes(want), want + " is drawn: " + text);
  }
});

test("a record's text stays text: no node is made from it", () => {
  const body = draw(record("worktrees"), langspan());
  const tags = [];
  const walk = (n) => { tags.push(n.tag); n.kids.forEach(walk); };
  walk(body);
  assert.ok(!tags.some((t) => t === "img"), "a path in a record never becomes an element");
  assert.ok(body.text.includes("<img src=x onerror=alert(1)>.py"), "it is drawn as the text it is");
});

test("a dry run says why it has no numbers and draws no zero", () => {
  const body = draw(record("worktrees", { dry_run: true }), langspan({ dry_run: true }));
  assert.ok(body.text.includes("No numbers: a dry run"), body.text);
  assert.ok(!/(^|\s)0(\s|$)/.test(body.text), "no bare zero: " + body.text);
});

test("records that are not one task draw the error, not columns", () => {
  const body = draw(record("worktrees", { seed: 1 }), langspan());
  assert.ok(body.text.includes("not the same task"), body.text);
});

test("the tab appears only when the dashboard answers /api/replay", async () => {
  globalThis.fetch = async () => ({ ok: false, status: 404 });
  ids["view-replay"].hidden = true;
  await startReplay();
  assert.equal(ids["view-replay"].hidden, true);
  globalThis.fetch = async () => ({ ok: true, status: 200, json: async () => ({ available: false, error: "no pair here" }) });
  await startReplay();
  assert.equal(ids["view-replay"].hidden, false);
  assert.ok(ids["replay-body"].text.includes("no pair here"));
});
