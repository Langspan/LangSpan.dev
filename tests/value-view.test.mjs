// The Value view's model (issue #658), run by tests/live_view.rs. It loads
// src/dashboard/dashboard-value.js as the page does, a plain script, and checks the
// figures, arrows, trend lines and chart shapes it makes from the answer
// `/api/value` is pinned to (fixtures/value-v1.json). Pure: no DOM, clock or
// network. The drawn page is scripts/dashboard-browser-check.mjs's.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

vm.runInThisContext(readFileSync(new URL("../src/dashboard/dashboard-value.js", import.meta.url), "utf8"));
const Value = globalThis.LangSpanValue;
const answer = () => JSON.parse(readFileSync(new URL("../fixtures/value-v1.json", import.meta.url), "utf8"));
// Times in UTC, so the tests don't depend on the machine's zone.
const clock = {
  hour: (ms) => new Date(ms).getUTCHours(),
  day: (ms) => new Date(ms).toISOString().slice(5, 10),
  window: (ms, hours, partial) => new Date(ms).toISOString().slice(5, 13) + "+" + hours + (partial ? ", so far" : ""),
};
const tiles = (m, specs = Value.WORK) => Object.fromEntries(specs.map((spec) => [spec.key, Value.tile(m, spec)]));
const keys = (m) => Object.fromEntries(Value.DORA.map((spec) => [spec.key, Value.dora(m, spec)]));
const tagged = (drawn, tag, cls) => drawn.shapes.filter(([t, attrs]) => t === tag && (!cls || String(attrs.class).split(" ").includes(cls)));
const rows = (values, key = "v") => values.map((v, i) => ({ at: i * 4 * 3600 * 1000, partial: false, [key]: v }));

test("the pinned answer becomes seven days of joined windows and both days", () => {
  const m = Value.model(answer());
  assert.equal(m.error, "");
  assert.deepEqual([m.rows.length, m.days, m.hours, m.connect], [42, 7, 4, false]);
  assert.equal(m.asof, Date.UTC(2026, 10, 25, 20, 30));
  const newest = m.rows[41];
  assert.deepEqual([newest.at, newest.partial], [Date.UTC(2026, 10, 25, 20), true]);
  // One row carries every source's figures for its window.
  for (const key of ["refused", "merged", "tok_out", "main_runs", "open"]) assert.equal(typeof newest[key], "number", key);
  assert.deepEqual([m.day.merged, m.day.fix, m.day.other, m.day.cfr, m.day.per_change, m.day.per_change_k], [1, 1, 0, 50, 187597, 188]);
  // Per change, input and output apart from cache reads: 61,997 + 619, and 124,981.
  assert.deepEqual([m.day.per_change_io, m.day.per_change_io_k, m.day.per_change_cache_k], [62616, 63, 125]);
  // 1 of 2 refused writes completed by the same session; 61,997 + 124,981 + 619 tokens.
  assert.deepEqual([m.day.settled_pct, m.day.tokens_m, m.before.settled_pct], [50, 0.2, undefined]);
  // No agent counted as working, so no merged-per-agent figure: never a division by zero.
  assert.equal(m.day.per_agent, undefined);
  assert.equal(Value.figures([{ merged: 6, feat: 1, fix: 2 }, { conc: 2.5 }]).per_agent, 2.4);
  assert.equal(m.confounders.length, 16);
});

test("DORA's four keys are the server's 7 days, each with its band", () => {
  const m = Value.model(answer()), four = keys(m);
  assert.deepEqual(Object.keys(four), ["deploys", "lead_h", "cfr", "recover_min"]);
  const read = (t) => [t.state, t.value, t.unit, t.band, t.tone];
  // One release in 7 days is 0.1 a day, high; the band is the server's.
  assert.deepEqual(read(four.deploys), ["full", "0.1", "a day", "High", "good"]);
  assert.deepEqual(read(four.lead_h), ["full", "27.0", "h", "High", "good"]);
  assert.deepEqual(read(four.cfr), ["full", "50", "%", "Low", "bad"]);
  assert.deepEqual(read(four.recover_min), ["full", "60", "min", "High", "good"]);
  const days = Value.daily(m);
  assert.equal(days.length, 7);
  assert.deepEqual([days[6].partial, days[5].partial, days[6].deploys, typeof days[6].cfr], [true, false, 1, "number"]);
  const drawn = Value.spark(days, "deploys");
  assert.deepEqual(drawn.shapes.map(([tag]) => tag), ["path", "circle"]);
  assert.equal(Value.spark(days.slice(0, 1), "deploys"), null, "one day is no trend");
  const unbanded = answer();
  unbanded.github.dora.bands.cfr = "<b>Elite</b>";
  assert.deepEqual(read(keys(Value.model(unbanded)).cfr), ["full", "50", "%", null, "none"]);
  const work = tiles(Value.model(answer()), Value.WORK);
  assert.deepEqual([work.settled_pct.value, work.settled_pct.unit, work.iface.delta.text, work.per_agent.state], ["50", "%", "+1", "none"]);
  // Agents working at once has no better direction: its arrow is never green or red.
  assert.equal(Value.delta(3, 2, null, Value.FORMAT.one).tone, "none");
});

test("an arrow is green when better, red when worse, and flat when too small to show", () => {
  const { delta, FORMAT } = Value;
  assert.deepEqual([delta(3, 5, "down", FORMAT.count).tone, delta(3, 5, "up", FORMAT.count).tone], ["good", "bad"]);
  assert.equal(delta(8, 31, "down", FORMAT.points).text, "−23 pts");
  assert.equal(delta(3.7, 1.9, "down", FORMAT.hours).text, "+1.8 h");
  assert.equal(delta(2, 24, "down", FORMAT.minutes).said, "down 22 min, better than the 24 hours before");
  assert.equal(delta(359000, 308000, "down", FORMAT.tokens).text, "+51k");
  assert.equal(delta(2.61, 2.6, "up", FORMAT.one).text, "No change");
  assert.equal(delta(0, 0, "up", FORMAT.count).dir, "flat");
  for (const missing of [null, undefined, NaN, "7"]) assert.equal(delta(1, missing, "up", FORMAT.count).text, "No earlier value");
});

test("GitHub figures keep their place until GitHub is connected", () => {
  for (const [state, done] of [["no_cli", [false, false, false]], ["off", [true, null, false]], ["signed_out", [true, false, true]]]) {
    const off = answer();
    off.github = { source: "GitHub, read through gh", state, detail: "why", command: "git -C '/r <b>' config langspan.dashboardGithub true" };
    const m = Value.model(off), four = keys(m);
    assert.equal(m.connect, true, state);
    assert.deepEqual(Object.values(four).map((t) => t.state), ["full", "full", "connect", "connect"], state);
    assert.equal(Value.daily(m)[6].cfr, undefined, "no GitHub day is made up");
    assert.equal(m.rows[41].open, undefined, "no GitHub figure is made up");
    const sheet = Value.steps(m.github);
    assert.deepEqual(sheet.map((s) => s.done), done, state);
    assert.deepEqual(sheet.map((s) => s.command), ["brew install gh", "gh auth login", off.github.command]);
  }
});

test("a source that failed says why on its own tiles and the rest still show", () => {
  const broken = answer();
  broken.github = { source: "GitHub, read through gh", state: "error", error: "gh api failed: rate limited" };
  broken.delivery = { source: "Git", state: "failed", error: "no branch" };
  const m = Value.model(broken), four = keys(m);
  assert.equal(m.connect, false);
  assert.deepEqual([four.cfr.state, four.cfr.why], ["failed", "gh api failed: rate limited"]);
  assert.deepEqual([four.deploys.state, four.deploys.why], ["failed", "no branch"]);
  assert.deepEqual(Value.daily(m), [], "neither source has its days");
  // Tokens answered, but tokens per change needs Git's merged changes.
  assert.equal(m.rows.length, 42);
  assert.equal(m.rows[40].tok_out, 619);
  const partly = answer();
  delete partly.coordination;
  assert.equal(tiles(Value.model(partly), Value.WORK).iface.why, "The answer has no coordination figures.");
});

test("another version of the answer is refused whole, with what to do", () => {
  for (const version of [2, undefined]) {
    const m = Value.model(Object.assign(answer(), { version }));
    assert.match(m.error, /reads version 1 .* Restart langspan dashboard/);
    assert.equal(m.rows.length, 0);
    assert.ok(Object.values(tiles(m)).every((t) => t.state === "failed" && t.why === m.error));
  }
  assert.match(Value.model(null).error, /sent none/);
});

test("the trend is the least-squares line over closed windows with a value", () => {
  const value = (row) => row.v;
  const line = Value.trend(rows([1, 3, 5, 7]), value);
  assert.deepEqual([line.from, line.to, line.y(0), line.y(3)], [0, 3, 1, 7]);
  assert.equal(Value.trend(rows([1, 3]), value), null, "two windows are no trend");
  const open = rows([1, 3, 5, 100]);
  open[3].partial = true;
  assert.deepEqual([Value.trend(open, value).to, Value.trend(open, value).y(3)], [2, 7], "the partial window is left out");
  const gaps = Value.trend(rows([2, null, 4, undefined, 6]), value);
  assert.deepEqual([gaps.from, gaps.to, gaps.slope], [0, 4, 1]);
  assert.equal(Value.trend(rows([9, 3, 0, 0]), value).y(3), 0, "never below zero");
});

test("an axis has four even steps, whole ones for counts", () => {
  assert.deepEqual([2, 100, 347, 0.3, 0].map((max) => Value.ceiling(max)), [2, 100, 400, 0.4, 4]);
  assert.deepEqual([1, 2, 5, 9, 41].map((max) => Value.ceiling(max, true)), [4, 4, 8, 12, 80]);
});

test("a bar chart draws each value once, the partial window lighter, with the trend and target", () => {
  const data = rows([2, 0, 4, 6, 8], "cfr");
  data[4].partial = true;
  const drawn = Value.plot(data, { kind: "bars", series: [{ key: "cfr", label: "Failed", color: "s1", over: "sbad" }], unit: "%", target: { v: 5, label: "Elite: 5%" } }, clock);
  assert.deepEqual([drawn.W, drawn.H, drawn.trend, drawn.empty], [520, 190, true, false]);
  const bars = tagged(drawn, "rect").filter(([, a]) => a.class !== "hit");
  assert.equal(bars.length, 4, "a zero draws no bar");
  // Neutral at or under the target, red only above it.
  assert.deepEqual(bars.map(([, a]) => a.class), ["s1", "s1", "sbad", "sbad partial"]);
  // Taller values are taller bars on one shared baseline.
  assert.ok(bars[0][1].height < bars[1][1].height && bars[1][1].height < bars[2][1].height);
  assert.equal(new Set(bars.map(([, a]) => a.y + a.height)).size, 1);
  assert.equal(tagged(drawn, "line", "target").length, 1);
  assert.equal(tagged(drawn, "text", "target-label")[0][2], "Elite: 5%");
  assert.equal(tagged(drawn, "line", "trend").length, 1);
  const titles = tagged(drawn, "rect", "hit").map((shape) => shape[3]);
  assert.deepEqual(titles, ["01-01T00+4: Failed 2%", "01-01T04+4: Failed 0%", "01-01T08+4: Failed 4%", "01-01T12+4: Failed 6%", "01-01T16+4, so far: Failed 8%"]);
  // The day's first window is labelled; no shape carries markup or a style.
  assert.deepEqual(tagged(drawn, "text").filter(([, a]) => a.y === 184).map((shape) => shape[2]), ["01-01"]);
  assert.ok(drawn.shapes.every(([, attrs]) => !("style" in attrs)));
});

test("a stack sums its series and trends the total; a line skips windows without a value", () => {
  const data = [[1, 2, 3], [0, 0, 0], [4, 0, 1], [2, 2, 2]].map(([feat, fix, other], i) => ({ at: i, partial: false, feat, fix, other }));
  const series = [{ key: "feat", label: "Features", color: "s1" }, { key: "fix", label: "Fixes", color: "s2" }, { key: "other", label: "Docs, tests and CI", color: "s3" }];
  const stack = Value.plot(data, { kind: "stack", series, whole: true }, clock);
  assert.deepEqual(["s1", "s2", "s3"].map((c) => tagged(stack, "rect", c).length), [3, 2, 3]);
  const first = ["s1", "s2", "s3"].map((c) => tagged(stack, "rect", c)[0][1]);
  assert.ok(first[0].y > first[1].y && first[1].y > first[2].y, "stacked upward in series order");
  assert.equal(tagged(stack, "rect", "hit")[0][3], "01-01T00+4: Features 1, Fixes 2, Docs, tests and CI 3");
  const lead = rows([null, 3, undefined, 9, 6], "lead_h");
  lead[4].partial = true;
  const line = Value.plot(lead, { kind: "line", series: [{ key: "lead_h", label: "Lead time", color: "s1" }], unit: " h" }, clock);
  assert.equal(tagged(line, "path", "line")[0][1].d.split("L").length, 3);
  assert.deepEqual([tagged(line, "circle", "dot").length, tagged(line, "circle", "open").length], [2, 1]);
  assert.equal(tagged(line, "text", "end")[0][2], "6 h");
  assert.equal(line.trend, false, "two closed windows with a value are no trend");
  assert.equal(tagged(line, "rect", "hit")[0][3], "01-01T00+4: Lead time none");
  const none = Value.plot(rows([0, null, 0]), { kind: "bars", series: [{ key: "v", label: "V", color: "s1" }] }, clock);
  assert.equal(none.empty, true);
});

test("every charted value is also in the table", () => {
  const m = Value.model(answer());
  const t = Value.table(m.rows.slice(-2), [["Merged", "merged"], ["Lead time (h)", "lead_h"], ["Tokens (M)", "tokens_m"]], clock, 4);
  assert.deepEqual(t.head, ["Window", "Merged", "Lead time (h)", "Tokens (M)"]);
  assert.deepEqual(t.body, [["11-25T16+4", "1", "27", "0.2"], ["11-25T20+4, so far", "0", "", "0"]]);
});

test("value delivered counts each release's features and fixes and the work still waiting", () => {
  const m = Value.model(answer()), v = Value.delivered(m);
  // v0.1.0, 3 hours ago, released the feature; the fix of an hour ago waits on main.
  assert.deepEqual(v.releases.map((r) => [r.tag, r.feature, r.bug]), [["v0.1.0", 1, 0]]);
  assert.deepEqual([v.day, v.before], [{ feature: 1, bug: 0 }, { feature: 0, bug: 0 }]);
  assert.deepEqual([v.waiting.bug, v.waiting.total, v.waiting.promoted, v.waiting.oldest], [1, 1, 1, Date.UTC(2026, 10, 25, 19, 30)]);
  assert.equal(v.waiting.hours, 1);
  const none = answer();
  none.delivery.waiting = { total: 0, oldest: null };
  assert.equal(Value.delivered(Value.model(none)).waiting.hours, null, "nothing waits");
});

test("the work mix is each class's share beside the target's two marks", () => {
  const m = Value.model(answer());
  const day = Value.mix(m.delivery.mix.last_24h, m.delivery.policy);
  assert.deepEqual([day.total, day.target, day.ticks], [1, { feature: 70, bug: 20, enabler: 10 }, [70, 90]]);
  assert.deepEqual(day.parts.map((p) => [p.key, p.count, p.share]), [["feature", 0, 0], ["bug", 1, 100], ["enabler", 0, 0], ["unclassified", 0, 0]]);
  const week = Value.mix(m.delivery.mix.last_7d, m.delivery.policy);
  assert.equal(week.parts.reduce((n, p) => n + p.count, 0), week.total);
  assert.deepEqual(Value.mix(m.delivery.mix.last_7d, { state: "failed" }).ticks, [], "no target, no marks");
});

test("work in progress lists each area's sessions, the answer's over-limit mark, then those with no area", () => {
  const pinned = Value.model(answer()).wip;
  assert.deepEqual([pinned.ok, pinned.limit, pinned.working, pinned.rows], [true, 1, 0, []]);
  const w = Value.wip({ state: "ok", per_area: 1, working: 4, no_issue: 1,
    areas: [{ area: "area: H The person's view", sessions: 2, issues: [10, 15, "x"], over: true }, { area: "area: F", sessions: 1, issues: [3], over: "yes" }],
    no_area: { sessions: 1, issues: [9] } });
  assert.deepEqual(w.rows.map((r) => [r.area, r.sessions, r.issues, r.over]),
    [["area: H The person's view", 2, [10, 15], true], ["area: F", 1, [3], false], ["", 1, [9], false]]);
  assert.deepEqual([w.over, w.no_issue, w.limit], [1, 1, 1]);
  const off = Value.wip({ state: "no_github", working: 2, detail: "run gh" });
  assert.deepEqual([off.ok, off.why, off.working, off.rows], [false, "run gh", 2, []]);
  assert.deepEqual([Value.wip(null).ok, Value.wip(null).limit], [false, null]);
});

test("a ghost chart is a fixed shape", () => {
  const ghost = Value.ghost();
  assert.equal(tagged(ghost, "rect", "ghost").length, 18);
  assert.deepEqual(Value.ghost(), ghost);
});

// Issue #726: hooks turned away register no session, so the coordination
// figures leave them out, and the section says so and from where.
test("the coordination section names hooks the coordinator turned away", () => {
  for (const none of [undefined, null, [], "x", [null, 3]]) assert.equal(Value.refused(none), "", JSON.stringify(none));
  const row = (id, root, registered) => ({ workspace_id: id, root, registered_root: registered, refusals: 12, age_ms: 1000 });
  const one = Value.refused([row("lsd-shared", "/v/lsd/shared", "/v/lsd/wt/shared")]);
  assert.ok(one.startsWith("Not counted: the coordinator turned away the hooks of 1 checkout in the last 30 minutes"), one);
  assert.ok(one.includes("/v/lsd/shared (workspace lsd-shared, registered at /v/lsd/wt/shared)"), one);
  assert.ok(one.includes("before the coordinator last started, are not known"), one);
  const two = Value.refused([row("a", "/r/a", "/old/a"), row("b", "/r/b", "/old/b")]);
  assert.ok(two.includes("of 2 checkouts") && two.includes("/old/a); /r/b ("), two);
  // A peer-named root is text, never markup: the page places it with textContent.
  assert.ok(Value.refused([row("<b>", "<img src=x onerror=1>", "")]).includes("<img src=x onerror=1>"));
});

test("the landing queue lists what waits and how long each queued landing waited", () => {
  const pinned = Value.model(answer()).queue;
  assert.deepEqual([pinned.ok, pinned.waiting.length, pinned.longest, pinned.day.ran, pinned.day.landed], [true, 1, 3600000, 1, 1]);
  assert.deepEqual([pinned.ran[0].waited, pinned.ran[0].result], [3600000, "landed"]);
  const q = Value.queue({ state: "ok", waiting: [{ commits: 2, queued_ms: 5, waited_ms: 60000 }, "junk"],
    last_24h: { ran: 3, landed: 2, wait_median_ms: 120000, wait_max_ms: 300000 }, ran: [{ commits: 1, waited_ms: 7, result: "conflict" }] });
  assert.deepEqual([q.waiting.length, q.waiting[0].waited, q.day.median, q.day.max, q.before.ran, q.ran[0].ran], [1, 60000, 120000, 300000, 0, null]);
  // An answer without the section, from an older dashboard server, shows nothing.
  assert.deepEqual([Value.queue(undefined).ok, Value.queue(undefined).waiting], [false, []]);
});
