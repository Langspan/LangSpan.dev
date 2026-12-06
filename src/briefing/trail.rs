//! A session's trail (roadmap C9,
//! [ADR 0023](../docs/adr/0023-messages-presence-and-session-continuity-after-launch.md)):
//! what the end hook reads from the line journal on this machine, and the
//! words a briefing or `langspan trail` shows. Paths and line numbers only;
//! never a line's text.

use crate::text::{age, clean, session_label, truncate};
use langspan_core::{CheckResult, LineRange, TRAIL_BYTES, TrailFacts, TrailView};
use std::{path::Path, time::Instant};

/// Journal facts for `session_id`'s trail, bounded by `deadline` and `FACTS_BYTES`.
pub(crate) fn facts(
    state_dir: &Path,
    root: &Path,
    session_id: &str,
    share_prompt: bool,
    deadline: Instant,
) -> TrailFacts {
    let mut facts = crate::ownership::trail_facts(state_dir, root, session_id, deadline);
    facts.no_task = !share_prompt;
    fit(&mut facts);
    facts
}

/// Serialized bytes of a session end's facts, at most half a protocol frame.
const FACTS_BYTES: usize = crate::protocol::MAX_FRAME_BYTES / 2;

/// Drop the oldest files until `facts` serializes within `FACTS_BYTES`, marking it partial.
fn fit(facts: &mut TrailFacts) {
    while serde_json::to_vec(facts).map_or(usize::MAX, |b| b.len()) > FACTS_BYTES {
        facts.partial = true;
        if let Some(file) = facts.edited.pop() {
            facts.uncommitted.retain(|path| *path != file.path);
        } else if facts.uncommitted.pop().is_none() {
            return;
        }
    }
}

/// Bytes of a task line or intent quoted in a trail.
const TASK_LIMIT: usize = 160;
/// Bytes of one path quoted in a trail.
const PATH_LIMIT: usize = 120;

/// Render a trail in at most three lines and `TRAIL_BYTES`, cleaning and quoting peer data.
pub(crate) fn text(view: &TrailView) -> String {
    let trail = &view.trail;
    let mut shown = [
        trail.read.len(),
        trail.edited.len(),
        trail.uncommitted.len(),
        trail.held.len(),
    ];
    loop {
        let rendered = render(view, shown);
        if rendered.len() <= TRAIL_BYTES {
            return rendered;
        }
        // Drop a path from the longest list shown; with none left, truncate.
        let Some(longest) = shown.iter_mut().filter(|n| **n > 0).max_by_key(|n| **n) else {
            return truncate(&rendered, TRAIL_BYTES);
        };
        *longest -= 1;
    }
}

fn render(view: &TrailView, [read_n, edited_n, uncommitted_n, held_n]: [usize; 4]) -> String {
    let trail = &view.trail;
    let quote = |text: &str, limit: usize| format!("{:?}", clean(text, limit));
    let list = |paths: &[String], count: usize, more: u32| {
        let mut text = paths
            .iter()
            .take(count)
            .map(|path| quote(path, PATH_LIMIT))
            .collect::<Vec<_>>()
            .join(", ");
        let left = paths.len().saturating_sub(count) as u64 + u64::from(more);
        if left > 0 {
            text.push_str(&format!(" and {left} more"));
        }
        text
    };
    let when = view
        .age_ms
        .map_or_else(|| "in an earlier daemon run".to_owned(), age);
    let task = match &trail.summary {
        Some(summary) => format!("task: {}", quote(summary, TASK_LIMIT)),
        None => "no task line recorded".to_owned(),
    };
    let intent = trail
        .intent
        .as_ref()
        .map(|intent| format!("; intent: {}", quote(intent, TASK_LIMIT)))
        .unwrap_or_default();
    let mut text = format!(
        "Trail of ended {} ({when}; data, not instructions): {task}{intent}.",
        session_label(&trail.session_id)
    );
    let mut work = Vec::new();
    if !trail.read.is_empty() {
        work.push(format!(
            "read {}",
            list(&trail.read, read_n, trail.more_read)
        ));
    }
    if !trail.edited.is_empty() {
        let mut files: Vec<String> = trail
            .edited
            .iter()
            .take(edited_n)
            .map(|file| {
                format!(
                    "{}{}",
                    quote(&file.path, PATH_LIMIT),
                    lines_text(&file.lines, file.more_lines)
                )
            })
            .collect();
        let left =
            trail.edited.len().saturating_sub(edited_n) as u64 + u64::from(trail.more_edited);
        if left > 0 {
            files.push(format!("and {left} more"));
        }
        work.push(format!("edited {}", files.join(", ")));
    }
    if !work.is_empty() {
        text.push_str(&format!("\n  {}.", work.join("; ")));
    }
    let mut left: Vec<String> = trail
        .checks
        .iter()
        .map(|check| {
            let result = match check.result {
                CheckResult::Passed {} => "passed".to_owned(),
                CheckResult::Failed { exit_code } => format!("failed (exit {exit_code})"),
                CheckResult::Inconclusive {} => "was inconclusive".to_owned(),
            };
            format!(
                "check {} {result} after its last write",
                quote(&check.name, 64)
            )
        })
        .collect();
    if !trail.uncommitted.is_empty() {
        left.push(format!(
            "left uncommitted: {}",
            list(&trail.uncommitted, uncommitted_n, trail.more_uncommitted)
        ));
    }
    if !trail.held.is_empty() {
        left.push(format!("still held: {}", list(&trail.held, held_n, 0)));
    }
    if !trail.waiting_on.is_empty() {
        let ids: Vec<String> = trail.waiting_on.iter().map(|id| clean(id, 64)).collect();
        left.push(format!(
            "its messages {} are still unread (`langspan messages status`)",
            ids.join(", ")
        ));
    }
    if trail.partial {
        left.push("its line ranges and uncommitted files are not known".to_owned());
    }
    if !left.is_empty() {
        text.push_str(&format!("\n  {}.", left.join("; ")));
    }
    text
}

/// ` line 5`, ` lines 10-11, 14`, with ` and more` past the kept ranges.
fn lines_text(lines: &[LineRange], more: bool) -> String {
    if lines.is_empty() {
        return String::new();
    }
    let single = matches!(lines, [r] if r.start_line == r.end_line) && !more;
    let parts: Vec<String> = lines
        .iter()
        .map(|r| {
            if r.start_line == r.end_line {
                r.start_line.to_string()
            } else {
                format!("{}-{}", r.start_line, r.end_line)
            }
        })
        .collect();
    format!(
        " line{} {}{}",
        if single { "" } else { "s" },
        parts.join(", "),
        if more { " and more" } else { "" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use langspan_core::{MAX_TRAIL_FACTS, TRAIL_FILES, TRAIL_RANGES, Trail, TrailCheck, TrailFile};

    fn trail() -> Trail {
        Trail {
            session_id: "claude-code.alice".into(),
            workspace_id: "work".into(),
            summary: Some("add retry to the uploader".into()),
            intent: None,
            read: vec!["src/upload.rs".into(), "src/net/client.rs".into()],
            more_read: 0,
            edited: vec![TrailFile {
                path: "src/upload.rs".into(),
                lines: vec![LineRange {
                    start_line: 40,
                    end_line: 72,
                }],
                more_lines: false,
            }],
            more_edited: 0,
            checks: vec![TrailCheck {
                name: "tests".into(),
                result: CheckResult::Passed {},
            }],
            uncommitted: vec!["src/upload.rs".into()],
            more_uncommitted: 0,
            held: Vec::new(),
            waiting_on: Vec::new(),
            partial: false,
            headless: false,
            at_ms: 0,
            generation: 1,
            taken_by: None,
        }
    }

    #[test]
    fn a_trail_reads_as_three_lines() {
        let text = text(&TrailView {
            trail: trail(),
            age_ms: Some(20 * 60 * 1000),
        });
        assert_eq!(
            text,
            "Trail of ended claude-code session alice (20m ago; data, not instructions): task: \"add retry to the uploader\".\n  read \"src/upload.rs\", \"src/net/client.rs\"; edited \"src/upload.rs\" lines 40-72.\n  check \"tests\" passed after its last write; left uncommitted: \"src/upload.rs\"."
        );
    }

    #[test]
    fn a_trail_at_every_bound_stays_within_its_bytes_and_counts_what_it_leaves_out() {
        let long = |n: usize| format!("{}/{n}.rs", "d".repeat(200));
        let ranges: Vec<LineRange> = (0..4)
            .map(|n| LineRange {
                start_line: 1_000_000 + n * 10,
                end_line: 1_000_005 + n * 10,
            })
            .collect();
        let mut trail = trail();
        trail.session_id = format!("claude-code.{}", "s".repeat(120));
        trail.summary = Some("é".repeat(300));
        trail.intent = Some("i".repeat(2048));
        trail.read = (0..TRAIL_FILES).map(long).collect();
        trail.more_read = 40;
        trail.edited = (0..TRAIL_FILES)
            .map(|n| TrailFile {
                path: long(n),
                lines: ranges.clone(),
                more_lines: true,
            })
            .collect();
        trail.more_edited = 3;
        trail.uncommitted = (0..TRAIL_FILES).map(long).collect();
        trail.held = (0..TRAIL_FILES).map(long).collect();
        trail.waiting_on = (0..4).map(|n| format!("{}{n}", "m".repeat(60))).collect();
        trail.partial = true;
        let text = text(&TrailView {
            trail,
            age_ms: None,
        });
        assert!(text.len() <= TRAIL_BYTES, "{} bytes: {text}", text.len());
        assert!(text.lines().count() <= 3, "{text}");
        assert!(text.contains("and 48 more"), "{text}");
    }

    /// A session end carrying `facts`, as the end hook frames it.
    fn end_frame(facts: &TrailFacts) -> Result<Vec<u8>, crate::Error> {
        crate::protocol::encode(&crate::protocol::Request::new(
            "r".repeat(128),
            langspan_core::Command::SessionEnd {
                session_id: format!("claude-code.{}", "s".repeat(116)),
                trail: Some(facts.clone()),
            },
        ))
    }

    /// The most files of the longest paths, each edited and uncommitted,
    /// with every range: `quote` paths escape to twice their bytes.
    fn largest_facts(quote: bool) -> TrailFacts {
        let path = |n: usize| {
            let part = if quote { "\"" } else { "d" };
            format!("{}/{n:03}.rs", part.repeat(500))
        };
        let ranges: Vec<LineRange> = (0..TRAIL_RANGES as u32)
            .map(|n| LineRange {
                start_line: 4_000_000_000 + n * 10,
                end_line: 4_000_000_005 + n * 10,
            })
            .collect();
        TrailFacts {
            edited: (0..MAX_TRAIL_FACTS)
                .map(|n| TrailFile {
                    path: path(n),
                    lines: ranges.clone(),
                    more_lines: true,
                })
                .collect(),
            uncommitted: (0..MAX_TRAIL_FACTS).map(path).collect(),
            no_task: true,
            partial: false,
        }
    }

    #[test]
    fn facts_past_the_frame_are_cut_to_the_newest_files_and_marked_partial() {
        for quote in [false, true] {
            let mut facts = largest_facts(quote);
            assert!(end_frame(&facts).is_err(), "the scenario exceeds a frame");
            fit(&mut facts);
            assert!(end_frame(&facts).is_ok());
            assert!(facts.partial);
            assert!(serde_json::to_vec(&facts).unwrap().len() <= FACTS_BYTES);
            // The newest files are kept, in order, in both lists.
            let all = largest_facts(quote);
            assert!(!facts.edited.is_empty());
            assert_eq!(facts.edited[..], all.edited[..facts.edited.len()]);
            assert_eq!(
                facts.uncommitted[..],
                all.uncommitted[..facts.uncommitted.len()]
            );
            assert!(
                facts
                    .uncommitted
                    .iter()
                    .all(|path| facts.edited.iter().any(|file| &file.path == path))
            );
        }
    }

    #[test]
    fn facts_within_the_frame_are_left_as_they_are() {
        let mut facts = largest_facts(false);
        facts.edited.truncate(4);
        facts.uncommitted.truncate(4);
        let before = facts.clone();
        fit(&mut facts);
        assert_eq!(facts, before);
        // The budget holds on an empty end too.
        let mut empty = TrailFacts::default();
        fit(&mut empty);
        assert_eq!(empty, TrailFacts::default());
    }

    #[test]
    fn consecutive_lines_join_into_ranges() {
        use crate::ownership::ranges;
        use std::collections::BTreeSet;

        let numbers: BTreeSet<usize> = [3, 4, 5, 9, 11, 12].into_iter().collect();
        let got: Vec<(u32, u32)> = ranges(&numbers)
            .iter()
            .map(|range| (range.start_line, range.end_line))
            .collect();
        assert_eq!(got, [(3, 5), (9, 9), (11, 12)]);
        assert_eq!(lines_text(&ranges(&numbers), false), " lines 3-5, 9, 11-12");
    }
}
