//! `GET /api/value` (issue #669): the figures the dashboard's Value view
//! draws, in four-hour windows with the last and previous 24 hours, from
//! three local sources: the coordinator's event log, the branch's Git
//! history and the Claude Code transcripts. Each section names its source
//! and stands alone, so one that cannot be read says why and the others
//! still answer. No figure is judged by a model and nothing reaches the
//! network: the same log, history, transcripts and time give the same answer.

// layer: application

mod history;
mod log;
mod windows;

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::tokens;
pub(crate) use log::Log;
use windows::Span;

/// The answer's shape; a breaking change raises it.
const VERSION: u64 = 1;

/// What the coordinator figures leave out or mix in.
const CONFOUNDERS: [&str; 5] = [
    "Refused writes are those the hooks saw. A write made outside the hooks is neither refused nor counted.",
    "A refused write counts as completed when the same session later holds one of its paths. That shows it wrote the file, not that the result was right.",
    "Events recorded before the coordinator's first clock anchor have no wall time. They are counted as undated and left out of the windows.",
    "A session counts as working for 10 minutes after each timed tool step (a read, an operation or a refused write), as the Live view counts it. A lease alone has no time and is not counted.",
    "A release is a tag on the branch's first-parent line. A tag elsewhere is not counted, and a change with no release yet has no lead time.",
];

/// Where the Git and transcript figures come from.
pub(crate) struct Sources {
    pub(crate) root: PathBuf,
    /// The branch changes merge onto; `None` reads `origin/HEAD`.
    pub(crate) onto: Option<String>,
    /// The Claude Code folder, or why it is unknown.
    pub(crate) claude_dir: Result<PathBuf, String>,
}

/// One section: its source, then each window's figures and both days'.
fn section(
    source: String,
    now_ms: u64,
    mut figures: impl FnMut(Span) -> Value,
) -> Map<String, Value> {
    let windows = windows::windows(now_ms).into_iter().map(|(from, span)| {
        let mut row =
            json!({"t": windows::minute(from), "partial": span.to < from + windows::WINDOW_MS});
        merge(&mut row, figures(span));
        row
    });
    let windows: Vec<Value> = windows.collect();
    let [day, before] = windows::days(now_ms);
    let mut out = Map::new();
    out.insert("source".into(), source.into());
    out.insert("state".into(), "ok".into());
    out.insert("windows".into(), windows.into());
    out.insert("last_24h".into(), figures(day));
    out.insert("previous_24h".into(), figures(before));
    out
}

fn merge(into: &mut Value, from: Value) {
    if let (Some(into), Value::Object(from)) = (into.as_object_mut(), from) {
        into.extend(from);
    }
}

fn failed(source: &str, error: impl std::fmt::Display) -> Value {
    json!({"source": source, "state": "failed", "error": error.to_string()})
}

/// The remote-tracking branch `refs/remotes/origin/HEAD` names, such as
/// `origin/main`, as Git records it.
fn origin_head(root: &Path) -> Result<String, crate::Error> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let args = [
        "symbolic-ref",
        "--quiet",
        "--short",
        "refs/remotes/origin/HEAD",
    ];
    let named = crate::git::output(root, &args, deadline, 4096).map_err(|_| {
        format!(
            "{} has no origin/HEAD to name the branch; pass --onto BRANCH",
            root.display()
        )
    })?;
    Ok(String::from_utf8_lossy(&named).trim().to_owned())
}

/// What the adapters read for one answer: each source, or why it could not
/// be read.
pub(crate) struct Read {
    git_source: String,
    git: Result<history::History, String>,
    transcripts: Result<tokens::Transcripts, String>,
}

/// Read the branch's history and the transcripts for the answer at `now_ms`.
pub(crate) fn read(sources: &Sources, now_ms: u64) -> Read {
    let since = windows::first(now_ms);
    let onto = (sources.onto.clone()).map_or_else(|| origin_head(&sources.root), Ok);
    let git_source = format!(
        "Git: first-parent commits and tags of {} in {}",
        onto.as_deref().unwrap_or("origin/HEAD"),
        sources.root.display()
    );
    // A week more, so a change released in the windows has its first commit.
    let back = since.saturating_sub(7 * 86_400_000);
    let git = onto.and_then(|onto| history::History::read(&sources.root, &onto, back));
    let transcripts = (sources.claude_dir.clone())
        .and_then(|dir| tokens::transcripts(&dir, since).map_err(|error| error.to_string()));
    Read {
        git_source,
        git: git.map_err(|error| error.to_string()),
        transcripts,
    }
}

/// The whole answer at `now_ms`, from what `read` found and the
/// coordinator's log folded so far (or why it could not be read), with
/// whether that reached the log's end.
pub(crate) fn answer(log: Result<(&mut Log, bool), String>, read: &Read, now_ms: u64) -> Value {
    let since = windows::first(now_ms);
    let coordination = match log {
        Ok((log, complete)) => {
            log.settle();
            let source = "the coordinator's event log".to_owned();
            let mut out = section(source, now_ms, |span| log.figures(span));
            out.insert("events".into(), log.events.into());
            out.insert("complete".into(), complete.into());
            out.insert("undated".into(), log.undated.into());
            out.insert("refusal_kinds".into(), json!(log.kinds));
            Value::Object(out)
        }
        Err(error) => failed("the coordinator's event log", error),
    };
    let delivery = match &read.git {
        Ok(history) => {
            let mut out = section(read.git_source.clone(), now_ms, |span| {
                history.figures(span)
            });
            out.insert("releases".into(), history.releases(since));
            Value::Object(out)
        }
        Err(error) => failed(&read.git_source, error),
    };
    let tokens = match &read.transcripts {
        Ok(found) => {
            let source = format!(
                "Claude Code transcripts under {}, counted as langspan tokens counts them",
                found.projects.display()
            );
            let merged = read.git.as_ref().ok();
            let mut out = section(source, now_ms, |span| usage(&found.tally, merged, span));
            out.insert("files".into(), found.files.into());
            out.insert("messages".into(), found.tally.messages.len().into());
            out.insert("unread_lines".into(), found.tally.unread_lines.into());
            Value::Object(out)
        }
        Err(error) => failed("Claude Code transcripts", error),
    };
    let confounders: Vec<&str> = CONFOUNDERS
        .iter()
        .chain(&tokens::CONFOUNDERS)
        .copied()
        .collect();
    json!({
        "version": VERSION,
        "asof": windows::minute(now_ms),
        "window_hours": windows::WINDOW_MS / windows::HOUR_MS,
        "coordination": coordination,
        "delivery": delivery,
        "tokens": tokens,
        "github": {"source": "GitHub", "state": "off",
            "detail": "Change failure rate, recovery time, the backlog and pull request flow come from GitHub. This dashboard does not read GitHub yet."},
        "confounders": confounders,
    })
}

/// A span's token counts, and with the merged changes its tokens per change,
/// rounded down as `langspan tokens` rounds it.
fn usage(tally: &tokens::Tally, merged: Option<&history::History>, span: Span) -> Value {
    let sum = (tally.messages.values())
        .filter(|(at, _)| span.holds(*at))
        .fold(tokens::Usage::default(), |sum, (_, counted)| {
            sum.plus(counted)
        });
    let merged = merged.map(|history| history.merged(span));
    json!({
        "tok_in": sum.uncached_input(),
        "tok_cache": sum.cache_read_input_tokens,
        "tok_out": sum.output_tokens,
        "per_change": merged.filter(|n| *n > 0).map(|n| sum.total() / n),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use langspan_core::RecordedEvent;

    const H: u64 = 3_600_000;
    /// 2026-11-25T20:30Z: the newest window, from 20:00, is partial.
    const NOW: u64 = 1_795_638_600_000;
    const SLICE: &str = include_str!("../../tests/fixtures/tokens/claude-transcript-slice.jsonl");

    fn log() -> Log {
        let start = NOW - 4 * H;
        let refused = |session: &str, path: &str, at_ms: u64| {
            json!({"type": "write_refused", "session_id": session, "workspace_id": "w",
                "kind": "stale_base", "paths": [path], "at_ms": at_ms, "generation": 1})
        };
        let notice = |id: &str, at_ms: u64, dependents: &[&str]| {
            json!({"type": "interface_changed", "notice": {"notice_id": id,
                "workspace_id": "w", "path": "a.rs", "changes": [], "dependents": dependents,
                "by_session": null, "at_ms": at_ms, "generation": 1}})
        };
        let events = [
            refused("s0", "a.rs", 1),
            json!({"type": "clock_anchored", "anchor": {"generation": 1, "clock_ms": 0, "wall_ms": start}}),
            json!({"type": "source_observed", "session_id": "s1", "files": [], "origin": "read",
                "at_ms": 5 * 60_000, "generation": 1}),
            refused("s1", "a.rs", 10 * 60_000),
            refused("s2", "b.rs", 20 * 60_000),
            json!({"type": "lease_granted", "lease": {"lease_id": "l", "session_id": "s1",
                "workspace_id": "w", "paths": ["a.rs"], "generation": 1, "expires_at_ms": 0,
                "status": "active"}}),
            notice("n1", 30 * 60_000, &["b.rs"]),
            notice("n2", 31 * 60_000, &[]),
            json!({"type": "briefing_delivered", "session_id": "s1", "signature": "x",
                "told_at_ms": 40 * 60_000}),
            json!({"type": "message_sent", "message": {"message_id": "m", "workspace_id": "w",
                "from": "s1", "to": {"kind": "everyone"}, "text": "SECRET", "paths": []},
                "at_ms": 50 * 60_000, "generation": 1}),
        ];
        let mut log = Log::default();
        for (seq, event) in (1..).zip(events) {
            let event = serde_json::from_value(event).unwrap();
            log.add(&RecordedEvent { seq, event });
        }
        log
    }

    fn read() -> Read {
        let s = |hours_ago: u64| (NOW - hours_ago * H) / 1000;
        let history = format!(
            "c {} {} b\0fix: the second\nb {} {} a\0feat(x): the first\na {} {}\0start\n",
            s(2),
            s(1),
            s(30),
            s(30),
            s(80),
            s(80)
        );
        let refs = format!("{}\0b\0\0v0.1.0\n", s(3));
        let mut tally = tokens::Tally::default();
        SLICE
            .lines()
            .for_each(|line| tally.add(Some(line.as_bytes())));
        Read {
            git_source: "Git: first-parent commits and tags of main in /repo".into(),
            git: history::History::parse(&history, &refs).map_err(|e| e.to_string()),
            transcripts: Ok(tokens::Transcripts {
                projects: "/claude/projects".into(),
                files: 1,
                tally,
            }),
        }
    }

    /// The version 1 page for a fixed log, history and transcript slice at a
    /// fixed time, pinned in `fixtures/value-v1.json`; the same inputs give
    /// it again. `LANGSPAN_UPDATE_GOLDEN=1` rewrites the file.
    #[test]
    fn fixed_inputs_give_the_golden_page() {
        let page = answer(Ok((&mut log(), true)), &read(), NOW);
        assert_eq!(answer(Ok((&mut log(), true)), &read(), NOW), page);
        let text = serde_json::to_string_pretty(&page).unwrap() + "\n";
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/value-v1.json");
        if std::env::var_os("LANGSPAN_UPDATE_GOLDEN").is_some() {
            std::fs::write(&path, &text).unwrap();
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        assert!(
            !text.contains("SECRET") && !text.contains("the first"),
            "no text is served"
        );
        let [day, before] = [
            &page["coordination"]["last_24h"],
            &page["coordination"]["previous_24h"],
        ];
        assert_eq!(
            (&day["refused"], &day["settled"], &day["iface"]),
            (&json!(2), &json!(1), &json!(1))
        );
        assert_eq!(before["refused"], 0);
        assert_eq!(page["coordination"]["undated"], 1);
        assert_eq!(page["delivery"]["last_24h"]["merged"], 1);
        assert_eq!(page["delivery"]["previous_24h"]["merged"], 1);
        assert_eq!(page["tokens"]["windows"][40]["tok_out"], 619);
    }

    /// A source that cannot be read says why in its own section; the rest
    /// still answer, and GitHub is said to be off.
    #[test]
    fn each_source_fails_on_its_own() {
        let mut broken = read();
        broken.git = Err("no branch".into());
        let page = answer(Err("coordinator down".into()), &broken, NOW);
        assert_eq!(page["coordination"]["state"], "failed");
        assert_eq!(page["coordination"]["error"], "coordinator down");
        assert_eq!(page["delivery"]["error"], "no branch");
        assert_eq!(page["tokens"]["state"], "ok");
        assert_eq!(
            page["tokens"]["last_24h"]["per_change"],
            Value::Null,
            "nothing to divide by"
        );
        assert_eq!(page["github"]["state"], "off");
    }
}
