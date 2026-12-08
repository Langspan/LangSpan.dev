// The Moments and Scoreboard model (issue #492, part of #490): pure functions
// from `/api/events` version 2 rows to scenes worth replaying and to counts
// that name their source. No DOM, clock or network. A scene is classified
// from recorded rows only, so every scene lists the seq numbers it came from.
// The scoreboard makes no claim about what would have happened without
// LangSpan; a figure the log cannot give is "not measured", never zero.
// Paths are data, never interpreted.
"use strict";
var LangSpanMoments = (function () {
  // The scene types the feed's rows can establish. "Landed" comes only from
  // the `landing` field a row carries; a feed without it has no such scene,
  // never a guess. "Rename held" comes only from the `renamed` list a
  // `rename_held` row carries (issue #811).
  const SCENES = ["briefed", "held_then_wrote", "heard_a_change", "kept_apart", "talked", "landed", "rename_held"];
  const LABELS = {
    briefed: "Briefed",
    held_then_wrote: "Held then wrote",
    heard_a_change: "Heard a change",
    kept_apart: "Same files kept apart",
    talked: "Talked",
    landed: "Landed",
    rename_held: "Rename held",
  };
  // A write that follows its own hold within this long counts as the same scene.
  const RETRY_MS = 10 * 60 * 1000;
  // Idle time the tour skips: a gap longer than this between scenes is cut.
  const IDLE_MS = 60 * 1000;

  const shares = (a, b) => (a || []).some((p) => (b || []).includes(p));

  // The scenes in `events`, oldest first. `isEditTool` says whether a step's
  // tool changes files (the Live view's own rule); without it no
  // "Held then wrote" is found, since a command is not a write.
  function classify(events, isEditTool) {
    const rows = (Array.isArray(events) ? events : []).filter((e) => e && typeof e === "object").slice().sort((a, b) => a.seq - b.seq);
    const scenes = [];
    const add = (type, session, at, paths, seqs, peer, facts) =>
      scenes.push({ type, label: LABELS[type], session: session || "", peer: peer || "", at_ms: at == null ? null : at, paths: paths || [], seqs, facts: facts || [] });
    const wrote = typeof isEditTool === "function" ? isEditTool : () => false;
    const used = new Set();
    rows.forEach((e, i) => {
      if (e.type === "briefing_delivered") add("briefed", e.session_id, e.at_ms, [], [e.seq]);
      else if (e.type === "inflight_delivered" || e.type === "interface_alerted") add("heard_a_change", e.session_id, e.at_ms, e.paths, [e.seq]);
      else if (e.type === "remote_message_delivered") add("talked", e.session_id, e.at_ms, [], [e.seq]);
      else if (e.type === "landed" && e.landing && typeof e.landing === "object" && e.landing.commit && e.landing.onto) {
        const inputs = Array.isArray(e.landing.inputs) ? e.landing.inputs.filter((o) => typeof o === "string") : [];
        const short = (oid) => String(oid).slice(0, 8);
        const facts = ["onto " + e.landing.onto, "commit " + short(e.landing.commit)];
        if (inputs.length) facts.push("took in " + inputs.map(short).join(", "));
        add("landed", e.session_id, e.at_ms, e.paths, [e.seq], "", facts);
      }
      else if (e.type === "write_refused" && e.refusal === "rename_held") {
        // From the row's own `renamed` list only; a row without it gets no
        // scene. Names are repository text, never interpreted.
        const held = Array.isArray(e.renamed) ? e.renamed.filter((r) => r && typeof r.file === "string" && typeof r.name === "string") : [];
        if (held.length) add("rename_held", e.session_id, e.at_ms, e.paths, [e.seq], e.peer_session_id,
          held.map((r) => r.file + ": " + r.name + (typeof r.to === "string" ? " to " + r.to : " removed")));
      }
      else if (e.type === "write_refused") {
        // A hold by a peer on a path, answered by the same session's edit of
        // it afterwards (within RETRY_MS) is one scene; one never answered
        // that names a peer is the two kept apart.
        const later = rows.slice(i + 1).find((n) => !used.has(n.seq) && n.session_id === e.session_id && n.type === "operation_observed"
          && n.result === "succeeded" && wrote(n.tool) && shares(e.paths, n.paths)
          && (e.at_ms == null || n.at_ms == null || n.at_ms - e.at_ms <= RETRY_MS));
        if (later) {
          used.add(later.seq);
          add("held_then_wrote", e.session_id, e.at_ms, e.paths, [e.seq, later.seq], e.peer_session_id);
        } else if (e.refusal === "conflict" && e.peer_session_id) add("kept_apart", e.session_id, e.at_ms, e.paths, [e.seq], e.peer_session_id);
      }
    });
    return scenes;
  }

  // The tour: scenes in order, each with the idle time before it cut to at
  // most IDLE_MS, so playing it never waits on a quiet hour. `gap_ms` is the
  // time shown to wait; `skipped_ms` what was cut. Scenes without a time
  // follow the previous one with no wait.
  function tour(scenes) {
    let previous = null;
    return scenes.map((scene) => {
      const real = scene.at_ms != null && previous != null ? Math.max(0, scene.at_ms - previous) : 0;
      if (scene.at_ms != null) previous = scene.at_ms;
      const gap = Math.min(real, IDLE_MS);
      return Object.assign({}, scene, { gap_ms: gap, skipped_ms: real - gap });
    });
  }

  // Counts, each with the source it came from: the event log's rows, or
  // GitHub's answer passed in as `github` ({merged, state} from the value
  // data). `merge_conflicts` stays "not measured" until something measures
  // it; the page must never show it as 0.
  function scoreboard(events, github) {
    const rows = Array.isArray(events) ? events : [];
    const count = (pred) => rows.filter(pred).length;
    const gh = github && typeof github === "object" ? github : {};
    const merged = typeof gh.merged === "number" && Number.isFinite(gh.merged) && gh.state === "on";
    return [
      { key: "briefings", label: "Briefings delivered", value: count((e) => e.type === "briefing_delivered"), source: "event log" },
      { key: "holds", label: "Writes held", value: count((e) => e.type === "write_refused"), source: "event log" },
      { key: "changes_heard", label: "Changes heard before editing", value: count((e) => e.type === "inflight_delivered" || e.type === "interface_alerted"), source: "event log" },
      { key: "messages", label: "Messages delivered", value: count((e) => e.type === "remote_message_delivered"), source: "event log" },
      { key: "merged", label: "Changes merged", value: merged ? gh.merged : null, source: "GitHub", note: merged ? "" : "not measured: GitHub is off" },
      { key: "merge_conflicts", label: "Merge conflicts", value: null, source: "none", note: "not measured" },
    ];
  }

  // What a person reads for one scene of the tour: its name, who took part,
  // the paths, the source seq numbers, and the idle time the tour cut.
  // Every value from the log is placed as text by the page, never as markup.
  const seconds = (ms) => (ms >= 60000 ? Math.round(ms / 60000) + " min" : Math.round(ms / 1000) + " s");
  function describe(scene) {
    const sessions = [scene.session, scene.peer].filter((s) => s);
    const seqs = scene.seqs.length === 1 ? "event " + scene.seqs[0] : "events " + scene.seqs.join(", ");
    return {
      title: scene.label,
      sessions,
      paths: scene.paths.slice(),
      facts: (scene.facts || []).slice(),
      seqs,
      skipped: scene.skipped_ms > 0 ? seconds(scene.skipped_ms) + " of quiet time skipped" : "",
    };
  }

  // One scoreboard line as shown. A count the log cannot give reads
  // "Not measured", never 0.
  function describeCount(count) {
    const measured = typeof count.value === "number";
    return { label: count.label, shown: measured ? String(count.value) : "Not measured", source: count.source === "none" ? "no source yet" : count.source, note: count.note || "" };
  }

  return { SCENES, LABELS, IDLE_MS, RETRY_MS, classify, tour, scoreboard, describe, describeCount };
})();
if (typeof module !== "undefined") module.exports = LangSpanMoments;
