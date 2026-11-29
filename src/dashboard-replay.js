// The side-by-side replay's model (issue #495, part of #172 and #490): pure
// functions from two benchmark run records of one task, one in the
// `worktrees` arm and one in the `langspan` arm (benchmarks/coordination/
// run-record.schema.json, version 10), to what the page draws: a label for
// each run, each arm's outcome from the oracle, and the arm's timeline. No
// DOM, clock or network, and no text of its own beyond fixed labels: every
// figure is the record's. It shows a number only for a real run (a Claude
// Code run that was not a dry run, finished, and whose oracle reported);
// anything else shows why it has none, never a zero. Paths and notes come
// from a repository and are text, never markup.
"use strict";
var LangSpanReplay = (function () {
  const VERSION = 10;
  const FAMILY = "discovered_change";
  const ARMS = { worktrees: "Worktrees only", langspan: "With LangSpan" };
  const MAX_ITEMS = 200;
  const num = (v) => (typeof v === "number" && Number.isFinite(v) ? v : null);
  const obj = (v) => (v !== null && typeof v === "object" && !Array.isArray(v) ? v : {});
  const list = (v) => (Array.isArray(v) ? v.filter((x) => x !== null && typeof x === "object" && !Array.isArray(x)) : []);
  const text = (v) => (typeof v === "string" ? v : "");
  const seconds = (s) => Number(s.toFixed(1)) + " s";

  // Why a record carries no numbers, or "" when it is a real, measured run.
  function unmeasured(r) {
    if (r.dry_run !== false) return "a dry run, which measures nothing";
    if (r.agent !== "claude-code") return "a stand-in, not a real agent";
    if (r.status !== "succeeded") return "a run that ended " + (text(r.status) || "without a status");
    return "";
  }

  // One figure: its words, and whether it is measured.
  const known = (value) => ({ state: "measured", text: String(value) });
  const none = (why) => ({ state: "none", text: why });

  function outcome(r, why) {
    const stale = obj(r.stale_callers);
    const reported = stale.status === "reported";
    const gap = (what) => none(why ? "No numbers: " + why : what);
    const writes = !why && reported && num(stale.writes_admitted) !== null ? known(stale.writes_admitted)
      : gap("The oracle did not report stale-name writes" + (text(stale.reason) ? ": " + text(stale.reason) : "") + ".");
    const build = !why && ["passed", "failed"].includes(r.integrated_tests) ? known(r.integrated_tests)
      : gap("The combined build was not run.");
    let fixed = gap("The oracle did not report a fix time.");
    if (!why && reported) {
      if (num(stale.fixed_after_s) !== null) fixed = known(seconds(stale.fixed_after_s));
      else if (num(stale.unfixed) > 0) fixed = known("Not fixed: " + stale.unfixed + " stale file" + (stale.unfixed === 1 ? "" : "s") + " at the end");
      else if (stale.stale_files === 0) fixed = known("Nothing went stale");
    }
    return { writes, build, fixed };
  }

  // The arm's timeline: each file going stale or being fixed, at the seconds
  // after the change the oracle gives, in that order; then, for an arm with
  // LangSpan, where it held a write (the record gives no time for a hold,
  // so it is listed, not placed on the clock).
  function timeline(r, why) {
    const items = [];
    if (why) return items;
    const stale = obj(r.stale_callers);
    const kinds = { stale_at_change: "Went stale at the change", stale_write: "Stale name written", fixed: "Fixed" };
    for (const item of list(stale.items).slice(0, MAX_ITEMS)) {
      if (num(item.after_s) === null || !kinds[item.kind]) continue;
      items.push({ kind: item.kind, after_s: item.after_s, session: num(item.session), path: text(item.path), text: kinds[item.kind] });
    }
    // A stable sort, so equal times keep the oracle's order.
    return items.map((item, i) => [item, i]).sort((a, b) => a[0].after_s - b[0].after_s || a[1] - b[1]).map((pair) => pair[0]);
  }

  function holds(r, why) {
    const refusals = obj(r.refusals);
    if (why || r.arm !== "langspan" || refusals.status !== "reported") return [];
    return list(refusals.items).slice(0, MAX_ITEMS).map((item) => ({
      session: num(item.session), kind: text(item.kind), paths: Array.isArray(item.paths) ? item.paths.filter((p) => typeof p === "string") : [],
      followed_by: text(item.followed_by),
    }));
  }

  function label(r, why) {
    const versions = obj(r.versions);
    const models = Array.isArray(versions.models) ? versions.models.filter((m) => typeof m === "string") : [];
    const date = /^\d{4}-\d{2}-\d{2}/.exec(text(r.started_at));
    return {
      date: date ? date[0] : "",
      host: text(versions.agent_cli) ? (r.agent === "claude-code" ? "Claude Code " : "") + versions.agent_cli : text(r.agent),
      model: models.join(", ") || text(versions.requested_model),
      runs: 1,
      sessions: num(r.sessions),
      measured: why === "",
    };
  }

  // The pair as the page reads it. `error` is set, with what to do, when the
  // records are not one task's worktrees run and LangSpan run.
  function model(pair) {
    const p = obj(pair);
    const records = { worktrees: obj(p.worktrees), langspan: obj(p.langspan) };
    let error = "";
    for (const [arm, r] of Object.entries(records)) {
      if (!error && (r.record_type !== "coordination_run" || r.schema_version !== VERSION)) {
        error = "The " + arm + " record is not a version " + VERSION + " coordination run. Replay it with a record from the matching benchmark.";
      } else if (!error && r.arm !== arm) {
        error = "The " + arm + " record is for the " + text(r.arm) + " arm. Give each arm its own run.";
      } else if (!error && r.family !== FAMILY) {
        error = "The " + arm + " record is for " + text(r.family) + ", and this replay shows " + FAMILY + ". Give it a " + FAMILY + " run.";
      }
    }
    if (!error && (records.worktrees.seed !== records.langspan.seed || records.worktrees.sessions !== records.langspan.sessions)) {
      error = "The two runs are not the same task: their seeds or session counts differ. Pair runs of one seed and session count.";
    }
    if (error) return { error, arms: [] };
    return {
      error,
      arms: Object.keys(ARMS).map((arm) => {
        const r = records[arm];
        const why = unmeasured(r);
        return { arm, title: ARMS[arm], label: label(r, why), outcome: outcome(r, why), timeline: timeline(r, why), holds: holds(r, why) };
      }),
    };
  }

  return { model, VERSION, FAMILY };
})();
if (typeof globalThis !== "undefined") globalThis.LangSpanReplay = LangSpanReplay;
