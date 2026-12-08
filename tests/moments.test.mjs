// The Moments and Scoreboard model, src/dashboard/dashboard-moments.js (issue #492):
// pure, so these run on rows shaped like `/api/events` version 2 with no
// daemon, DOM or clock.
import test from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";

const M = createRequire(import.meta.url)("../src/dashboard/dashboard-moments.js");
const isEdit = (tool) => tool === "Edit";
const row = (seq, type, extra = {}) => ({ seq, type, session_id: "a", paths: [], at_ms: seq * 1000, ...extra });

test("a briefing, a heard change and a message are each one scene with their seq", () => {
  const scenes = M.classify([
    row(1, "briefing_delivered"),
    row(2, "inflight_delivered", { session_id: "b" }),
    row(3, "interface_alerted"),
    row(4, "remote_message_delivered"),
  ], isEdit);
  assert.deepEqual(scenes.map((s) => [s.type, s.seqs]), [["briefed", [1]], ["heard_a_change", [2]], ["heard_a_change", [3]], ["talked", [4]]]);
  assert.equal(scenes[0].label, "Briefed");
});

test("a hold answered by the same session's edit of that path is one Held then wrote scene", () => {
  const scenes = M.classify([
    row(1, "write_refused", { refusal: "stale_base", paths: ["src/x.rs"], peer_session_id: "b" }),
    row(2, "operation_observed", { tool: "Edit", result: "succeeded", paths: ["src/x.rs"] }),
  ], isEdit);
  assert.deepEqual(scenes.map((s) => [s.type, s.seqs, s.peer]), [["held_then_wrote", [1, 2], "b"]]);
});

test("a command, another session, another path or a late edit does not answer a hold", () => {
  const hold = row(1, "write_refused", { refusal: "stale_base", paths: ["x"] });
  const none = (after) => M.classify([hold, after], isEdit).filter((s) => s.type === "held_then_wrote");
  assert.equal(none(row(2, "operation_observed", { tool: "Bash", result: "succeeded", paths: ["x"] })).length, 0);
  assert.equal(none(row(2, "operation_observed", { tool: "Edit", result: "succeeded", paths: ["x"], session_id: "b" })).length, 0);
  assert.equal(none(row(2, "operation_observed", { tool: "Edit", result: "succeeded", paths: ["y"] })).length, 0);
  assert.equal(none(row(2, "operation_observed", { tool: "Edit", result: "succeeded", paths: ["x"], at_ms: 1000 + M.RETRY_MS + 1 })).length, 0);
  assert.equal(none(row(2, "operation_observed", { tool: "Edit", result: "failed", paths: ["x"] })).length, 0);
});

test("one edit answers one hold, and without an edit rule no write is found", () => {
  const rows = [
    row(1, "write_refused", { paths: ["x"] }),
    row(2, "write_refused", { paths: ["x"] }),
    row(3, "operation_observed", { tool: "Edit", result: "succeeded", paths: ["x"] }),
  ];
  assert.equal(M.classify(rows, isEdit).filter((s) => s.type === "held_then_wrote").length, 1);
  assert.equal(M.classify(rows).filter((s) => s.type === "held_then_wrote").length, 0);
});

test("an unanswered conflict that names a peer is Same files kept apart; other refusals are not", () => {
  const scenes = M.classify([
    row(1, "write_refused", { refusal: "conflict", paths: ["x"], peer_session_id: "b" }),
    row(2, "write_refused", { refusal: "conflict", paths: ["y"] }),
    row(3, "write_refused", { refusal: "commit_held", peer_session_id: "b" }),
  ], isEdit);
  assert.deepEqual(scenes.map((s) => [s.type, s.peer]), [["kept_apart", "b"]]);
});

test("rows arrive in any order and garbage rows are ignored", () => {
  const scenes = M.classify([row(2, "briefing_delivered"), null, 7, row(1, "briefing_delivered")], isEdit);
  assert.deepEqual(scenes.map((s) => s.seqs[0]), [1, 2]);
  assert.deepEqual(M.classify(undefined, isEdit), []);
});

test("the tour cuts idle time to IDLE_MS and says how much it skipped", () => {
  const scenes = M.classify([
    row(1, "briefing_delivered", { at_ms: 0 }),
    row(2, "briefing_delivered", { at_ms: 5000 }),
    row(3, "briefing_delivered", { at_ms: 5000 + 3600 * 1000 }),
  ], isEdit);
  const t = M.tour(scenes);
  assert.deepEqual(t.map((s) => [s.gap_ms, s.skipped_ms]), [[0, 0], [5000, 0], [M.IDLE_MS, 3600 * 1000 - M.IDLE_MS]]);
});

test("the scoreboard counts the log, shows GitHub only when on, and never shows conflicts as zero", () => {
  const rows = [row(1, "briefing_delivered"), row(2, "briefing_delivered"), row(3, "write_refused"), row(4, "inflight_delivered"), row(5, "remote_message_delivered")];
  const board = Object.fromEntries(M.scoreboard(rows, { merged: 9, state: "on" }).map((c) => [c.key, c]));
  assert.deepEqual([board.briefings.value, board.holds.value, board.changes_heard.value, board.messages.value], [2, 1, 1, 1]);
  assert.equal(board.briefings.source, "event log");
  assert.deepEqual([board.merged.value, board.merged.source], [9, "GitHub"]);
  assert.equal(board.merge_conflicts.value, null);
  assert.equal(board.merge_conflicts.note, "not measured");
  const off = Object.fromEntries(M.scoreboard([], { merged: 9, state: "off" }).map((c) => [c.key, c]));
  assert.equal(off.merged.value, null);
  assert.equal(off.briefings.value, 0);
  assert.ok(M.scoreboard([]).every((c) => c.source));
});

test("a scene is shown with its sessions, paths, source seq numbers and the idle time cut", () => {
  const rows = [
    row(1, "write_refused", { refusal: "conflict", paths: ["src/x.rs"], peer_session_id: "b", at_ms: 1000 }),
    row(9, "briefing_delivered", { session_id: "c", at_ms: 1000 + 3 * 3600 * 1000 }),
  ];
  const [first, second] = M.tour(M.classify(rows, isEdit)).map(M.describe);
  assert.deepEqual([first.title, first.sessions, first.paths, first.seqs, first.skipped], ["Same files kept apart", ["a", "b"], ["src/x.rs"], "event 1", ""]);
  assert.deepEqual([second.title, second.sessions, second.seqs], ["Briefed", ["c"], "event 9"]);
  assert.equal(second.skipped, "179 min of quiet time skipped");
  assert.equal(M.describe({ label: "L", session: "a", peer: "", at_ms: null, paths: [], seqs: [4, 6], skipped_ms: 0 }).seqs, "events 4, 6");
});

test("a landing is one scene read from its fields, with its seq", () => {
  const scenes = M.classify([
    row(2, "landed", { session_id: undefined, paths: ["src/b.rs"], landing: { onto: "trunk", commit: "0123456789abcdef", inputs: ["aaaaaaaa11", "bbbbbbbb22"] } }),
  ], isEdit);
  assert.deepEqual(scenes.map((s) => [s.type, s.label, s.seqs, s.session, s.paths]), [["landed", "Landed", [2], "", ["src/b.rs"]]]);
  assert.deepEqual(M.describe(scenes[0]).facts, ["onto trunk", "commit 01234567", "took in aaaaaaaa, bbbbbbbb"]);
});

test("a feed without the landing fields has no such scene", () => {
  const scenes = M.classify([
    row(1, "lease_granted", { paths: ["src/a.rs"] }),
    row(4, "landed"),
    row(5, "landed", { landing: { onto: "trunk" } }),
  ], isEdit);
  assert.deepEqual(scenes, []);
});

test("a count the log cannot give reads Not measured, never 0", () => {
  const lines = M.scoreboard([], null).map(M.describeCount);
  const byLabel = Object.fromEntries(lines.map((l) => [l.label, l]));
  assert.equal(byLabel["Merge conflicts"].shown, "Not measured");
  assert.equal(byLabel["Changes merged"].shown, "Not measured");
  assert.equal(byLabel["Changes merged"].note, "not measured: GitHub is off");
  assert.equal(byLabel["Briefings delivered"].shown, "0");
  assert.equal(byLabel["Briefings delivered"].source, "event log");
  assert.equal(byLabel["Merge conflicts"].source, "no source yet");
});

test("a held rename is one scene read from its renamed list, with the session and seq", () => {
  const scenes = M.classify([
    row(7, "write_refused", { session_id: "alice", refusal: "rename_held", peer_session_id: "bob", paths: ["src/config.rs"],
      renamed: [{ file: "src/config.rs", name: "parse_config", to: "load_config" }, { file: "src/config.rs", name: "old<b>" }] }),
  ], isEdit);
  assert.deepEqual(scenes.map((s) => [s.type, s.label, s.seqs, s.session, s.peer]), [["rename_held", "Rename held", [7], "alice", "bob"]]);
  assert.deepEqual(M.describe(scenes[0]).facts, ["src/config.rs: parse_config to load_config", "src/config.rs: old<b> removed"]);
});

test("a rename_held row without a renamed list has no scene", () => {
  const scenes = M.classify([
    row(1, "write_refused", { refusal: "rename_held", peer_session_id: "b", paths: ["src/x.rs"] }),
    row(2, "write_refused", { refusal: "rename_held", renamed: [] }),
    row(3, "write_refused", { refusal: "rename_held", renamed: [{ file: 1 }] }),
  ], isEdit);
  assert.deepEqual(scenes, []);
});
