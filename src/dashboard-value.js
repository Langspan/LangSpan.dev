// The Value view's model (issue #658, ADR 0045): pure functions from a
// `/api/value` version 1 answer to the figures, measured arrows, trend lines
// and chart shapes the page draws. No DOM, clock or network; the page passes
// the local time labels in. A figure is the server's, or a fixed rule on it
// stated here. Nothing is judged. A chart is a list of
// [tag, attributes, text, title] shapes the page turns into SVG nodes, with
// every text placed as text.
"use strict";
var LangSpanValue = (function () {
  const VERSION = 1;
  const num = (v) => (typeof v === "number" && Number.isFinite(v) ? v : null);
  const obj = (v) => (v !== null && typeof v === "object" && !Array.isArray(v) ? v : {});
  const list = (v) => (Array.isArray(v) ? v.filter((x) => x !== null && typeof x === "object" && !Array.isArray(x)) : []);
  const text = (v) => (typeof v === "string" ? v : "");
  const at = (t) => { const ms = Date.parse(text(t)); return Number.isNaN(ms) ? null : ms; };
  const px = (v) => Math.round(v * 10) / 10;
  const shown = (v) => Number(v.toFixed(2)).toLocaleString("en-US");

  // One window's, or one day's, figures from every source that answered,
  // with the rules the page adds: changes that are neither a feature nor a
  // fix, tokens in millions and per change in thousands, the share of
  // refused writes the same agent completed, and merged changes per agent
  // working at once.
  function figures(parts) {
    const f = {};
    for (const part of parts) for (const [key, value] of Object.entries(obj(part))) if (num(value) !== null) f[key] = value;
    if (f.merged !== undefined) f.other = Math.max(0, f.merged - (f.feat || 0) - (f.fix || 0));
    if (f.tok_in !== undefined) f.tokens_m = Number((((f.tok_in || 0) + (f.tok_cache || 0) + (f.tok_out || 0)) / 1e6).toFixed(1));
    if (f.per_change !== undefined) f.per_change_k = Math.round(f.per_change / 1e3);
    // Input and output per change, with cache reads apart, as `langspan tokens` shows them.
    if (f.per_change_in !== undefined) {
      f.per_change_io = (f.per_change_in || 0) + (f.per_change_out || 0);
      f.per_change_io_k = Math.round(f.per_change_io / 1e3);
      f.per_change_cache_k = Math.round((f.per_change_cache || 0) / 1e3);
    }
    if (f.refused) f.settled_pct = Math.round((100 * (f.settled || 0)) / f.refused);
    if (f.conc && f.merged !== undefined) f.per_agent = Number((f.merged / f.conc).toFixed(1));
    return f;
  }

  // The answer as the page reads it: each source with whether it answered
  // and why not, the windows joined by their start, and both days.
  function model(answer) {
    const a = obj(answer);
    const source = (name, good) => {
      const s = obj(a[name]);
      return Object.assign({}, s, { ok: s.state === good, why: text(s.error) || text(s.detail) || "The answer has no " + name + " figures." });
    };
    const sources = [source("coordination", "ok"), source("delivery", "ok"), source("tokens", "ok"), source("github", "on")];
    const [coordination, delivery, tokens, github] = sources;
    const error = a.version === VERSION ? "" : "This page reads version " + VERSION + " of the value data and the dashboard sent "
      + (num(a.version) === null ? "none" : "version " + a.version) + ". Restart langspan dashboard, then reload.";
    const answered = error ? [] : sources.filter((s) => s.ok);
    const windows = answered.map((s) => new Map(list(s.windows).map((w) => [w.t, w])));
    const rows = (answered.length ? list(answered[0].windows) : [])
      .map((w) => Object.assign(figures(windows.map((byStart) => byStart.get(w.t))), { at: at(w.t), partial: w.partial === true }))
      .filter((row) => row.at !== null);
    const hours = num(a.window_hours) || 4;
    return { error, asof: at(a.asof), hours, days: Math.round((rows.length * hours) / 24), rows,
      day: figures(answered.map((s) => s.last_24h)), before: figures(answered.map((s) => s.previous_24h)),
      coordination, delivery, tokens, github, connect: ["off", "no_cli", "signed_out"].includes(github.state), wip: wip(a.wip), queue: queue(a.queue),
      confounders: Array.isArray(a.confounders) ? a.confounders.filter((c) => typeof c === "string") : [] };
  }

  // Work in progress by area (issue #741): each area's sessions and issues,
  // over the policy's limit when the answer says so, then the sessions whose
  // issue has no area; or why there are no areas.
  function wip(section) {
    const s = obj(section), count = (v) => num(v) || 0;
    const issues = (v) => (Array.isArray(obj(v).issues) ? obj(v).issues.filter((n) => num(n) !== null) : []);
    const rows = list(s.areas).map((a) => ({ area: text(a.area), sessions: count(a.sessions), issues: issues(a), over: a.over === true }));
    const none = obj(s.no_area);
    if (count(none.sessions)) rows.push({ area: "", sessions: count(none.sessions), issues: issues(none), over: false });
    return { ok: s.state === "ok", why: text(s.error) || text(s.detail), limit: num(s.per_area), working: count(s.working),
      no_issue: count(s.no_issue), rows, over: rows.filter((r) => r.over).length };
  }

  // The landing queue (issue #814): the landings waiting for the
  // integration branch to turn green, how long each has waited, and of
  // those that ran, how many landed and how long they waited.
  function queue(section) {
    const s = obj(section), count = (v) => num(v) || 0;
    const day = (d) => ({ ran: count(obj(d).ran), landed: count(obj(d).landed), median: num(obj(d).wait_median_ms), max: num(obj(d).wait_max_ms) });
    const waiting = list(s.waiting).map((w) => ({ commits: count(w.commits), queued: num(w.queued_ms), waited: count(w.waited_ms) }));
    const ran = list(s.ran).map((r) => ({ commits: count(r.commits), queued: num(r.queued_ms), ran: num(r.ran_ms), waited: count(r.waited_ms), result: text(r.result) }));
    return { ok: s.state === "ok", why: text(s.error), waiting, longest: num(s.longest_waiting_ms), day: day(s.last_24h), before: day(s.previous_24h), ran };
  }

  // A figure and its unit, as the strip shows them.
  const FORMAT = {
    count: (v) => [Math.round(v).toLocaleString("en-US"), ""],
    one: (v) => [Number(v.toFixed(1)).toLocaleString("en-US"), ""],
    percent: (v) => [String(Math.round(v)), "%"],
    points: (v) => [String(Math.round(v)), "pts"],
    hours: (v) => (v < 1 ? [String(Math.round(v * 60)), "min"] : [v.toFixed(1), "h"]),
    minutes: (v) => (v < 90 ? [String(Math.round(v)), "min"] : [(v / 60).toFixed(1), "h"]),
    tokens: (v) => (v < 1e3 ? [String(Math.round(v)), ""] : v < 1e6 ? [String(Math.round(v / 1e3)), "k"] : [(v / 1e6).toFixed(1), "M"]),
  };
  // "51k" and "8%", but "1.8 h", "22 min" and "23 pts".
  const joined = ([value, unit]) => value + ("kM%".includes(unit) ? "" : " ") + unit;

  // A measured arrow: the change from the 24 hours before. `better` is "up",
  // "down", or null for a figure with no better direction. A change too
  // small to show reads as no change.
  function delta(now, before, better, format) {
    if (num(now) === null || num(before) === null) return { dir: "flat", tone: "none", text: "No earlier value", said: "no earlier value to compare with" };
    const size = joined(format(Math.abs(now - before)));
    if (size === joined(format(0))) return { dir: "flat", tone: "none", text: "No change", said: "no change from the 24 hours before" };
    const dir = now > before ? "up" : "down", tone = !better ? "none" : dir === better ? "good" : "bad";
    return { dir, tone, text: (dir === "up" ? "+" : "−") + size,
      said: dir + " " + size + (tone === "none" ? "" : tone === "good" ? ", better" : ", worse") + " than the 24 hours before" };
  }

  // DORA's four keys over the last 7 days (issue #743). Deployment
  // frequency is the week's releases over its 7 days.
  const DORA = [
    { key: "deploys", label: "Deployment frequency", format: "perDay", from: "delivery" },
    { key: "lead_h", label: "Lead time for changes", format: "hours", from: "delivery" },
    { key: "cfr", label: "Change failure rate", format: "percent", from: "github" },
    { key: "recover_min", label: "Time to restore", format: "minutes", from: "github" },
  ];
  // One DORA key: its week's value and band, or the state it is in, as `tile` gives it.
  function dora(m, spec) {
    const base = { key: spec.key, label: spec.label };
    if (spec.from === "github" && m.connect) return Object.assign(base, { state: "connect" });
    if (m.error || !m[spec.from].ok) return Object.assign(base, { state: "failed", why: m.error || m[spec.from].why });
    const d = obj(m[spec.from].dora), week = num(obj(d.last_7d)[spec.key]);
    if (week === null) return Object.assign(base, { state: "none" });
    const [value, unit] = spec.format === "perDay" ? [(week / 7).toFixed(1), "a day"] : FORMAT[spec.format](week);
    const band = ["Elite", "High", "Medium", "Low"].includes(obj(d.bands)[spec.key]) ? obj(d.bands)[spec.key] : null;
    return Object.assign(base, { state: "full", value, unit, week, band, tone: { Elite: "good", High: "good", Medium: "watch", Low: "bad" }[band] || "none" });
  }

  // Each of the 7 days of DORA's keys, from every source that answered,
  // joined by their start; the last day ends now.
  function daily(m) {
    const answered = [m.delivery, m.github].filter((s) => s.ok);
    const byStart = answered.map((s) => new Map(list(obj(s.dora).days).map((d) => [d.t, d])));
    const first = answered.length ? list(obj(answered[0].dora).days) : [];
    return first.map((d, i) => Object.assign(figures(byStart.map((b) => b.get(d.t))), { at: at(d.t), partial: i === first.length - 1 }))
      .filter((row) => row.at !== null);
  }

  // Value delivered (issue #743): the features and fixes the releases of
  // the last 24 hours, and of the 24 before, were the first to contain;
  // each release since the oldest window; and the work no release holds
  // yet, with the hours the oldest of it has waited.
  function delivered(m) {
    const d = m.delivery, now = m.asof, day = 24 * 3600 * 1000;
    const releases = list(d.releases).map((r) => ({ tag: text(r.tag), at: at(r.t), feature: num(r.feature) || 0, bug: num(r.bug) || 0,
      enabler: num(r.enabler) || 0, unclassified: num(r.unclassified) || 0 })).filter((r) => r.at !== null);
    const sum = (from, key) => releases.filter((r) => r.at > from && r.at <= from + day).reduce((total, r) => total + r[key], 0);
    const w = obj(d.waiting), oldest = at(w.oldest);
    return { releases, day: { feature: sum(now - day, "feature"), bug: sum(now - day, "bug") }, before: { feature: sum(now - 2 * day, "feature"), bug: sum(now - 2 * day, "bug") },
      waiting: { feature: num(w.feature) || 0, bug: num(w.bug) || 0, total: num(w.total) || 0, promoted: num(w.promoted) || 0, oldest,
        hours: oldest !== null && now !== null ? Math.max(0, now - oldest) / 3600e3 : null } };
  }

  // One window of the work mix against the policy's target: each class's
  // count and share, and the two marks of the target, after its features
  // and after its features and bugs.
  const CLASSES = ["feature", "bug", "enabler", "unclassified"];
  function mix(window, policy) {
    const w = obj(window), classes = obj(w.classes), target = obj(obj(policy).mix);
    const parts = CLASSES.map((key) => ({ key, count: num(obj(classes[key]).count) || 0, share: num(obj(classes[key]).share) }));
    const feature = num(target.feature), bug = num(target.bug);
    return { total: num(w.total) || 0, parts, target: feature === null || bug === null ? null : { feature, bug, enabler: num(target.enabler) },
      ticks: feature === null || bug === null ? [] : [feature, feature + bug] };
  }

  // A sparkline of `rows[key]`, at most W wide: a line and its last point.
  // Null with fewer than two values.
  function spark(rows, key, W = 200, H = 34) {
    const points = rows.map((row, i) => [i, num(row[key])]).filter(([, v]) => v !== null);
    if (points.length < 2) return null;
    const top = Math.max(1e-9, ...points.map(([, v]) => v)), X = (i) => px((i / Math.max(1, rows.length - 1)) * W), Y = (v) => px(H - 3 - (v / top) * (H - 6));
    const [i, v] = points[points.length - 1];
    return { W, H, shapes: [["path", { class: "line s1", d: points.map(([j, w], n) => (n ? "L" : "M") + X(j) + " " + Y(w)).join(" ") }],
      ["circle", { class: "dot s1", cx: X(i), cy: Y(v), r: 2.5 }]] };
  }
  const WORK = [
    { key: "settled_pct", label: "Overlaps settled by agents", better: "up", format: "percent", change: "points", from: "coordination" },
    { key: "iface", label: "Interface notices delivered", better: "up", format: "count", from: "coordination" },
    { key: "conc", label: "Agents working at once", better: null, format: "one", from: "coordination" },
    { key: "per_agent", label: "Landed per agent", better: "up", format: "one", from: "coordination" },
  ];

  // One tile in one of four states: `connect` (GitHub is not connected, so
  // the tile keeps its place with a dash), `failed` (its source could not be
  // read, with why), `none` (no value in the last 24 hours) or `full`.
  function tile(m, spec) {
    const base = { key: spec.key, label: spec.label };
    if (spec.from === "github" && m.connect) return Object.assign(base, { state: "connect" });
    if (m.error || !m[spec.from].ok) return Object.assign(base, { state: "failed", why: m.error || m[spec.from].why });
    const now = m.day[spec.key];
    if (num(now) === null) return Object.assign(base, { state: "none" });
    const [value, unit] = FORMAT[spec.format](now);
    return Object.assign(base, { state: "full", value, unit, delta: delta(now, m.before[spec.key], spec.better, FORMAT[spec.change || spec.format]) });
  }

  // The least-squares line over the closed windows that have a value; none
  // with fewer than 3 of them. It never goes below zero.
  function trend(rows, value) {
    const points = rows.map((row, i) => [i, row.partial ? null : value(row)]).filter(([, v]) => num(v) !== null);
    if (points.length < 3) return null;
    const n = points.length, sum = (f) => points.reduce((total, p) => total + f(p), 0);
    const sx = sum((p) => p[0]), sy = sum((p) => p[1]), sxx = sum((p) => p[0] * p[0]), sxy = sum((p) => p[0] * p[1]);
    const slope = (n * sxy - sx * sy) / (n * sxx - sx * sx), start = (sy - slope * sx) / n;
    return { from: points[0][0], to: points[n - 1][0], slope, y: (i) => Math.max(0, start + slope * i) };
  }

  // The top of an axis with four steps of 1, 2, 2.5 or 5 times a power of
  // ten; whole steps for counts.
  function ceiling(max, whole) {
    if (!(max > 0)) return 4;
    const power = 10 ** Math.floor(Math.log10(max / 4));
    const step = [1, 2, 2.5, 5, 10].map((s) => s * power).find((s) => s * 4 >= max);
    return 4 * (whole ? Math.ceil(step) : step);
  }

  const FRAME = { l: 40, r: 12, t: 16, b: 24 };
  function axis(shapes, W, H, top, Y) {
    for (let i = 0; i <= 4; i++) {
      const v = (top * i) / 4;
      shapes.push(["line", { class: "grid", x1: FRAME.l, x2: W - FRAME.r, y1: px(Y(v)), y2: px(Y(v)) }],
        ["text", { x: FRAME.l - 6, y: px(Y(v) + 4), "text-anchor": "end" }, shown(v)]);
    }
  }
  // A label under each local day's start, left out where it would run into
  // the one before it or past the chart's right edge.
  function days(shapes, starts, W, H, clock) {
    let free = 0;
    for (const [x, ms] of starts) {
      if (x < free || x > W - FRAME.r - 36) continue;
      shapes.push(["text", { x: px(x), y: H - 6 }, clock.day(ms)]);
      free = x + 44;
    }
  }

  // One chart of `rows`: gridlines, a label at each local day's first
  // window, bars side by side (`bars`), stacked (`stack`) or lines (`line`),
  // a bar above the target in its series' `over` colour where it has one,
  // the target, the dotted trend of the first series (of the total, for a
  // stack), and one hover title per window. `empty` when no window has a
  // value above zero, or with `zero` (a rate, where zero is a reading) when
  // none has a value at all.
  function plot(rows, spec, clock) {
    const { kind, series, target, unit = "", hours = 4, W = 520, H = 190 } = spec;
    const band = (W - FRAME.l - FRAME.r) / Math.max(1, rows.length), cx = (i) => FRAME.l + i * band + band / 2;
    const value = (row, s) => num(row[s.key]);
    const total = (row) => series.reduce((sum, s) => sum + (value(row, s) || 0), 0);
    const high = rows.map((row) => (kind === "stack" ? total(row) : Math.max(0, ...series.map((s) => value(row, s) || 0))));
    const top = ceiling(Math.max(0, ...high, target ? target.v * 1.15 : 0), spec.whole);
    const Y = (v) => H - FRAME.b - (Math.min(v, top) / top) * (H - FRAME.t - FRAME.b);
    const shapes = [];
    axis(shapes, W, H, top, Y);
    days(shapes, rows.map((row, i) => [FRAME.l + i * band, row.at]).filter(([, ms]) => clock.hour(ms) < hours), W, H, clock);
    if (target) {
      shapes.push(["line", { class: "target", x1: FRAME.l, x2: W - FRAME.r, y1: px(Y(target.v)), y2: px(Y(target.v)) }],
        ["text", { class: "target-label", x: W - FRAME.r, y: px(Y(target.v) - 5), "text-anchor": "end" }, target.label]);
    }
    if (kind === "line") {
      for (const s of series) {
        const points = rows.map((row, i) => [i, row]).filter(([, row]) => value(row, s) !== null);
        if (!points.length) continue;
        shapes.push(["path", { class: "line " + s.color, d: points.map(([i, row], j) => (j ? "L" : "M") + px(cx(i)) + " " + px(Y(value(row, s)))).join(" ") }]);
        for (const [i, row] of points) shapes.push(["circle", { class: (row.partial ? "open " : "dot ") + s.color, cx: px(cx(i)), cy: px(Y(value(row, s))), r: 3.5 }]);
        const [i, last] = points[points.length - 1];
        shapes.push(["text", { class: "end", x: px(cx(i) - 7), y: px(Y(value(last, s)) - 9), "text-anchor": "end" }, shown(value(last, s)) + unit]);
      }
    } else {
      const side = kind === "bars" ? (band - 4) / series.length : 0;
      rows.forEach((row, i) => {
        let base = 0;
        series.forEach((s, j) => {
          const v = value(row, s);
          if (!v) return;
          const y = Y(base + v), gap = kind === "stack" && j < series.length - 1 ? 2 : 0;
          const color = s.over && target && v > target.v ? s.over : s.color;
          shapes.push(["rect", { class: color + (row.partial ? " partial" : ""), x: px(FRAME.l + i * band + 2 + j * side),
            y: px(y), width: px(Math.max(1, side ? side - 1 : band - 4)), height: px(Math.max(1, Y(base) - y - gap)), rx: 2 }]);
          if (kind === "stack") base += v;
        });
      });
    }
    const line = trend(rows, kind === "stack" ? total : (row) => value(row, series[0]));
    if (line) shapes.push(["line", { class: "trend", x1: px(cx(line.from)), x2: px(cx(line.to)), y1: px(Y(line.y(line.from))), y2: px(Y(line.y(line.to))) }]);
    rows.forEach((row, i) => shapes.push(["rect", { class: "hit", x: px(FRAME.l + i * band), y: FRAME.t, width: px(band), height: H - FRAME.t - FRAME.b }, "",
      clock.window(row.at, hours, row.partial) + ": " + series.map((s) => s.label + " " + (value(row, s) === null ? "none" : shown(value(row, s)) + unit)).join(", ")]));
    const any = spec.zero ? rows.some((row) => series.some((s) => value(row, s) !== null)) : high.some((v) => v > 0);
    return { W, H, shapes, trend: line !== null, empty: !any };
  }

  // The bars a chart that needs GitHub keeps its place with: a fixed shape
  // that stands for no data and is hidden from assistive technology.
  function ghost(W = 520, H = 190) {
    const shapes = [], count = 18, band = (W - FRAME.l - FRAME.r) / count;
    for (let i = 0; i <= 4; i++) { const y = px(FRAME.t + (i * (H - FRAME.t - FRAME.b)) / 4); shapes.push(["line", { class: "grid", x1: FRAME.l, x2: W - FRAME.r, y1: y, y2: y }]); }
    for (let i = 0; i < count; i++) {
      const h = (H - FRAME.t - FRAME.b) * (0.18 + 0.5 * Math.abs(Math.sin(i * 1.7)));
      shapes.push(["rect", { class: "ghost", x: px(FRAME.l + i * band + 3), y: px(H - FRAME.b - h), width: px(band - 6), height: px(h), rx: 2 }]);
    }
    return { W, H, shapes };
  }

  // Every charted value as text: one row per window, one column per figure.
  function table(rows, columns, clock, hours) {
    return { head: ["Window", ...columns.map((c) => c[0])],
      body: rows.map((row) => [clock.window(row.at, hours, row.partial), ...columns.map((c) => (num(row[c[1]]) === null ? "" : shown(row[c[1]])))]) };
  }

  // The Connect GitHub steps, with the ones the dashboard has seen done. It
  // looks for gh, then the setting, and runs gh only once the setting is on,
  // so with the setting off it has not checked the sign-in.
  function steps(github) {
    const done = { no_cli: [false, false, false], off: [true, null, false], signed_out: [true, false, true], on: [true, true, true] }[github.state] || [null, null, null];
    return [
      { title: "Install the GitHub CLI", note: "Skip this if gh --version already works.", command: "brew install gh", done: done[0] },
      { title: "Sign in to GitHub", note: "The CLI’s own sign-in opens your browser.", command: "gh auth login", done: done[1] },
      { title: "Turn on GitHub data", note: "Read-only: LangSpan only reads runs, issues and pull requests.", command: text(github.command), done: done[2] },
    ];
  }

  // What the coordination figures leave out (issue #726): the checkouts whose
  // hooks the coordinator turned away in the last 30 minutes, from the Live
  // view's `refused_roots`. Those sessions never register, so no figure here
  // counts them. The coordinator keeps the refusals in memory only, so
  // earlier ones are not known. Empty when there are none.
  function refused(rows) {
    const named = list(rows).map((r) => text(r.root) + " (workspace " + text(r.workspace_id) + ", registered at " + text(r.registered_root) + ")");
    if (!named.length) return "";
    return "Not counted: the coordinator turned away the hooks of " + (named.length === 1 ? "1 checkout" : named.length + " checkouts")
      + " in the last 30 minutes, so their sessions are in none of these figures: " + named.join("; ")
      + ". Refusals before then, or before the coordinator last started, are not known. The Live view says how to rebind the workspace.";
  }

  return { model, figures, tile, dora, daily, delivered, mix, wip, queue, spark, delta, trend, ceiling, plot, ghost, table, steps, refused, FORMAT, DORA, WORK };
})();
