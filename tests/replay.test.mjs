// The side-by-side replay's model (issue #495), run by tests/live_view.rs. It
// loads src/dashboard/dashboard-replay.js as the page does, a plain script, and checks
// what it makes from two run records shaped as benchmarks/coordination/
// run-record.schema.json version 10 defines them. Pure: no DOM, clock or
// network.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

vm.runInThisContext(readFileSync(new URL("../src/dashboard/dashboard-replay.js", import.meta.url), "utf8"));
const Replay = globalThis.LangSpanReplay;

const record = (arm, extra = {}) => ({
  schema_version: 10, record_type: "coordination_run", arm, family: "discovered_change", sessions: 2, seed: 3,
  agent: "claude-code", dry_run: false, status: "succeeded", started_at: "2026-11-29T08:15:00Z",
  versions: { agent_cli: "2.1.332", requested_model: null, models: ["claude-opus-5-5"] },
  integrated_tests: "failed",
  stale_callers: { status: "reported", writes_admitted: 2, stale_files: 2, unfixed: 0, fixed_after_s: 41.25, items: [
    { session: 2, path: "shelf/features/gone.py", after_s: 12, kind: "stale_write" },
    { session: 2, path: "shelf/features/gone.py", after_s: 41.25, kind: "fixed" },
    { session: 2, path: "shelf/features/old.py", after_s: 0, kind: "stale_at_change" },
  ] },
  refusals: { status: "not_applicable", count: null, items: [], sessions_registered: null, admissions: null },
  ...extra,
});
const withLangspan = () => record("langspan", {
  integrated_tests: "passed",
  stale_callers: { status: "reported", writes_admitted: 0, stale_files: 0, unfixed: 0, fixed_after_s: null, items: [] },
  refusals: { status: "reported", count: 1, sessions_registered: 2, admissions: 5, items: [
    { seq: 9, session: 2, kind: "stale_base", paths: ["shelf/features/gone.py"], peer_session: "s1", followed_by: "admitted_later" },
  ] },
});
const pair = (a = record("worktrees"), b = withLangspan()) => ({ worktrees: a, langspan: b });

test("a real pair shows each arm's oracle outcome, labelled with its run", () => {
  const m = Replay.model(pair());
  assert.equal(m.error, "");
  const [worktrees, langspan] = m.arms;
  assert.deepEqual([worktrees.title, langspan.title], ["Worktrees only", "With LangSpan"]);
  assert.deepEqual(worktrees.label, { date: "2026-11-29", host: "Claude Code 2.1.332", model: "claude-opus-5-5", runs: 1, sessions: 2, measured: true });
  const read = (o) => [o.writes.text, o.build.text, o.fixed.text];
  assert.deepEqual(read(worktrees.outcome), ["2", "failed", "41.3 s"]);
  assert.deepEqual(read(langspan.outcome), ["0", "passed", "Nothing went stale"]);
  assert.equal(worktrees.outcome.writes.state, "measured");
});

test("the timeline is the oracle's, in time order, and LangSpan's holds follow its arm", () => {
  const [worktrees, langspan] = Replay.model(pair()).arms;
  assert.deepEqual(worktrees.timeline.map((e) => [e.after_s, e.kind]), [[0, "stale_at_change"], [12, "stale_write"], [41.25, "fixed"]]);
  assert.deepEqual(worktrees.holds, []);
  assert.deepEqual(langspan.holds, [{ session: 2, kind: "stale_base", paths: ["shelf/features/gone.py"], followed_by: "admitted_later" }]);
  assert.deepEqual(langspan.timeline, []);
});

test("a run that measured nothing shows why, never a zero", () => {
  for (const [extra, why] of [[{ dry_run: true }, "a dry run"], [{ agent: "standin" }, "a stand-in"], [{ status: "timed_out" }, "timed_out"]]) {
    const arm = Replay.model(pair(record("worktrees", extra))).arms[0];
    for (const cell of Object.values(arm.outcome)) {
      assert.equal(cell.state, "none");
      assert.match(cell.text, new RegExp("^No numbers: .*" + why));
    }
    assert.deepEqual([arm.timeline, arm.label.measured], [[], false]);
  }
});

test("an oracle that did not report says so, and an unfixed caller is not a time", () => {
  const unknown = record("worktrees", { integrated_tests: "unknown", stale_callers: { status: "unknown", reason: "a transcript is missing" } });
  const o = Replay.model(pair(unknown)).arms[0].outcome;
  assert.deepEqual([o.writes.state, o.build.state, o.fixed.state], ["none", "none", "none"]);
  assert.match(o.writes.text, /a transcript is missing/);
  const stuck = record("worktrees", { stale_callers: { status: "reported", writes_admitted: 1, stale_files: 1, unfixed: 1, fixed_after_s: null, items: [] } });
  assert.equal(Replay.model(pair(stuck)).arms[0].outcome.fixed.text, "Not fixed: 1 stale file at the end");
});

test("records that are not one task's pair of arms are refused with what to do", () => {
  const fails = (p, re) => assert.match(Replay.model(p).error, re);
  fails(pair(record("langspan")), /worktrees record is for the langspan arm/);
  fails(pair(record("worktrees", { family: "rename_vs_new_caller" })), /rename_vs_new_caller, and this replay shows discovered_change/);
  fails(pair(record("worktrees", { schema_version: 9 })), /not a version 10 coordination run/);
  fails(pair(record("worktrees", { seed: 4 })), /not the same task/);
  fails({}, /not a version 10/);
  assert.deepEqual(Replay.model(null).arms, []);
});

test("paths from a record stay text and a long list is bounded", () => {
  const items = Array.from({ length: 500 }, (_, i) => ({ session: 2, path: "<img src=x onerror=1>" + i, after_s: i, kind: "stale_write" }));
  const arm = Replay.model(pair(record("worktrees", { stale_callers: { status: "reported", writes_admitted: 500, stale_files: 1, unfixed: 1, fixed_after_s: null, items } }))).arms[0];
  assert.equal(arm.timeline.length, 200);
  assert.equal(arm.timeline[0].path, "<img src=x onerror=1>0");
});
