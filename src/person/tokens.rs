//! `langspan tokens` (#493): Claude Code tokens per merged change, by local
//! day, to watch the token overhead of the whole process over time.
//!
//! Deterministic across file read order: each assistant message ID counts
//! once (largest usage counts, earliest timestamp); each merged change is a
//! first-parent commit on the local day of its committer time, flagging
//! changes to `AGENTS.md`, `CLAUDE.md`, or `.claude/`.

use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, BufRead, BufReader},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::text::{BoundedLine, read_bounded_line};
pub(crate) use crate::usage::Usage;
use crate::{Error, git, person::today, time::Zone};

pub const DEFAULT_DAYS: i64 = 14;
pub const MAX_DAYS: i64 = 90;
/// Longer lines (large tool output) are skipped unread and counted.
const LINE_LIMIT: usize = 4 << 20;
const MAX_FILES: usize = 20_000;
const MAX_DEPTH: usize = 4;
const GIT_LIMIT: usize = 16 << 20;
const GIT_TIMEOUT: Duration = Duration::from_secs(20);
const DAY_MS: i64 = 86_400_000;

/// What the figures leave out or mix in; every answer carries them.
pub(crate) const CONFOUNDERS: [&str; 4] = [
    "Tokens are every Claude Code session in this folder, including work on other repositories and work never merged.",
    "A merged change is one first-parent commit; changes differ in size and difficulty.",
    "The trend reflects the whole process (models, prompts, tasks, people), not LangSpan alone; the coordination benchmark is the controlled measurement.",
    "Other hosts' sessions and deleted transcripts are not counted.",
];

#[derive(Deserialize)]
struct Line {
    #[serde(rename = "type")]
    kind: Option<String>,
    timestamp: Option<String>,
    message: Option<Message>,
}

#[derive(Deserialize)]
struct Message {
    id: Option<String>,
    usage: Option<Usage>,
}

/// Each message's earliest time and usage, by message ID.
#[derive(Debug, Default)]
pub(crate) struct Tally {
    pub(crate) messages: BTreeMap<String, (u64, Usage)>,
    /// Lines with a usage that could not be read: not JSON, over the line
    /// limit, or without a message ID or time.
    pub(crate) unread_lines: u64,
}

impl Tally {
    /// Count one transcript line; `None` is a line over the limit.
    pub(crate) fn add(&mut self, line: Option<&[u8]>) {
        let Some(line) = line else {
            self.unread_lines += 1;
            return;
        };
        if !line.windows(7).any(|w| w == b"\"usage\"") {
            return;
        }
        let Ok(parsed) = serde_json::from_slice::<Line>(line) else {
            self.unread_lines += 1;
            return;
        };
        let Some(Message {
            id,
            usage: Some(usage),
        }) = parsed.message
        else {
            return;
        };
        if parsed.kind.as_deref() != Some("assistant") {
            return;
        }
        let at = parsed
            .timestamp
            .as_deref()
            .and_then(|time| today::parse_rfc3339(time).ok());
        let (Some(id), Some(at)) = (id, at) else {
            self.unread_lines += 1;
            return;
        };
        self.messages
            .entry(id)
            .and_modify(|(seen, counted)| {
                *seen = (*seen).min(at);
                *counted = counted.max(usage);
            })
            .or_insert((at, usage));
    }

    fn read_from(&mut self, mut reader: impl BufRead) -> io::Result<()> {
        let mut buf = Vec::new();
        loop {
            match read_bounded_line(&mut reader, &mut buf, LINE_LIMIT)? {
                BoundedLine::End => return Ok(()),
                BoundedLine::TooLong => self.add(None),
                BoundedLine::Read => self.add(Some(&buf)),
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Merge {
    at_ms: u64,
    process_files: Vec<String>,
}

/// Parse `git log -z --format=%x00%ct --name-only` output into merges.
fn merges(log: &[u8]) -> Result<Vec<Merge>, Error> {
    let mut found: Vec<Merge> = Vec::new();
    let note = |found: &mut [Merge], raw: &[u8]| {
        let path = String::from_utf8_lossy(raw);
        let name = path.rsplit('/').next().unwrap_or(&path);
        let process = matches!(name, "AGENTS.md" | "CLAUDE.md")
            || path.starts_with(".claude/")
            || path.contains("/.claude/");
        if process && let Some(merge) = found.last_mut() {
            merge.process_files.push(path.into_owned());
        }
    };
    let mut fields = log.split(|&byte| byte == 0).peekable();
    while let Some(field) = fields.next() {
        if field.is_empty() {
            if fields.peek().is_none() {
                break;
            }
            let seconds: u64 = fields
                .next()
                .and_then(|time| std::str::from_utf8(time).ok()?.parse().ok())
                .ok_or("Git's log had a commit without a committer time")?;
            found.push(Merge {
                at_ms: seconds.saturating_mul(1000),
                process_files: Vec::new(),
            });
            if let Some(first) = fields.next_if(|path| !path.is_empty()) {
                note(&mut found, first.strip_prefix(b"\n").unwrap_or(first));
            }
        } else {
            note(&mut found, field);
        }
    }
    Ok(found)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
struct Tokens {
    total: u64,
    uncached_input: u64,
    output: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct Day {
    day: String,
    merged: u64,
    tokens: Tokens,
    per_change: Option<Tokens>,
    process_changes: Vec<String>,
}

fn trend(
    tally: &Tally,
    merged: &[Merge],
    (first, last): (i64, i64),
    day_of: impl Fn(u64) -> i64,
) -> Vec<Day> {
    let mut usage: BTreeMap<i64, Usage> = BTreeMap::new();
    for &(at, counted) in tally.messages.values() {
        let sum = usage.entry(day_of(at)).or_default();
        *sum = sum.plus(&counted);
    }
    let mut changes: BTreeMap<i64, (u64, BTreeSet<String>)> = BTreeMap::new();
    for merge in merged {
        let entry = changes.entry(day_of(merge.at_ms)).or_default();
        entry.0 += 1;
        entry.1.extend(merge.process_files.iter().cloned());
    }
    (first..=last)
        .map(|day| {
            let sum = usage.get(&day).copied().unwrap_or_default();
            let tokens = Tokens {
                total: sum.total(),
                uncached_input: sum.uncached_input(),
                output: sum.output_tokens,
            };
            let (merged, process) = changes.remove(&day).unwrap_or_default();
            let (year, month, date) = crate::time::clock::civil_from_days(day);
            Day {
                day: format!("{year:04}-{month:02}-{date:02}"),
                merged,
                tokens,
                per_change: (merged > 0).then(|| Tokens {
                    total: tokens.total / merged,
                    uncached_input: tokens.uncached_input / merged,
                    output: tokens.output / merged,
                }),
                process_changes: process.into_iter().collect(),
            }
        })
        .collect()
}

/// What `tokens --json` prints.
#[derive(Debug, Serialize)]
pub struct Trend {
    onto: String,
    transcripts: String,
    files: usize,
    messages: usize,
    unread_lines: u64,
    days: Vec<Day>,
    confounders: [&'static str; 4],
}

/// Read the transcripts under `claude_dir` and the first-parent history of
/// `onto` in `root`, for the `days` local days to the one holding `now_ms`.
pub fn measure(
    claude_dir: &Path,
    root: &Path,
    onto: &str,
    days: i64,
    now_ms: u64,
) -> Result<Trend, Error> {
    if onto.is_empty() || onto.starts_with('-') {
        return Err(format!("--onto {onto:?} is not a branch name").into());
    }
    let zone = Zone::load(None)
        .ok_or("the system's time zone rules could not be read, so no local day can be told")?;
    let day_of = |at: u64| {
        let local =
            i64::try_from(at).unwrap_or(i64::MAX) + i64::from(zone.offset_minutes(at)) * 60_000;
        local.div_euclid(DAY_MS)
    };
    let last = day_of(now_ms);
    let first = last - (days - 1);
    let since_ms = u64::try_from((first - 1) * DAY_MS).unwrap_or(0);
    let read = transcripts(claude_dir, since_ms)?;
    let since_arg = format!("--since-as-filter=@{}", since_ms / 1000);
    let log = git::output(
        root,
        &[
            "log",
            "-z",
            "--first-parent",
            "--diff-merges=first-parent",
            "--no-renames",
            "--format=%x00%ct",
            "--name-only",
            &since_arg,
            "--end-of-options",
            onto,
            "--",
        ],
        Instant::now() + GIT_TIMEOUT,
        GIT_LIMIT,
    )
    .map_err(|error| {
        format!(
            "cannot read the history of {onto} in {}: {error}; check that --onto names a branch there and --root the repository",
            root.display()
        )
    })?;
    Ok(Trend {
        onto: onto.to_owned(),
        transcripts: read.projects.display().to_string(),
        files: read.files,
        messages: read.tally.messages.len(),
        unread_lines: read.tally.unread_lines,
        days: trend(&read.tally, &merges(&log)?, (first, last), day_of),
        confounders: CONFOUNDERS,
    })
}

/// What `transcripts` read.
pub(crate) struct Transcripts {
    pub(crate) projects: PathBuf,
    pub(crate) files: usize,
    pub(crate) tally: Tally,
}

/// Each message's usage in the `.jsonl` transcripts under `claude_dir`'s
/// `projects` folder changed at or after `since_ms`.
pub(crate) fn transcripts(claude_dir: &Path, since_ms: u64) -> Result<Transcripts, Error> {
    let projects = claude_dir.join("projects");
    if !projects.is_dir() {
        return Err(format!(
            "no Claude Code transcripts at {}: set CLAUDE_CONFIG_DIR to the folder Claude Code signs in with",
            projects.display()
        )
        .into());
    }
    let mut files = Vec::new();
    collect(
        &projects,
        UNIX_EPOCH + Duration::from_millis(since_ms),
        0,
        &mut files,
    )?;
    files.sort();
    let mut tally = Tally::default();
    for file in &files {
        let opened = std::fs::File::open(file)
            .map_err(|e| format!("cannot read {}: {e}", file.display()))?;
        tally
            .read_from(BufReader::new(opened))
            .map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    }
    Ok(Transcripts {
        projects,
        files: files.len(),
        tally,
    })
}

/// The `.jsonl` files under `dir` changed at or after `since`, without
/// following links.
fn collect(
    dir: &Path,
    since: SystemTime,
    depth: usize,
    files: &mut Vec<PathBuf>,
) -> Result<(), Error> {
    let entries =
        std::fs::read_dir(dir).map_err(|e| format!("cannot list {}: {e}", dir.display()))?;
    for entry in entries {
        let path = entry?.path();
        let meta = std::fs::symlink_metadata(&path)?;
        if meta.is_dir() && depth < MAX_DEPTH {
            collect(&path, since, depth + 1, files)?;
        } else if meta.is_file()
            && path.extension().is_some_and(|ext| ext == "jsonl")
            && meta.modified()? >= since
        {
            if files.len() == MAX_FILES {
                return Err(format!(
                    "more than {MAX_FILES} transcripts changed in the window under {}; ask for fewer --days",
                    dir.display()
                )
                .into());
            }
            files.push(path);
        }
    }
    Ok(())
}

fn millions(count: u64) -> String {
    let tenths = count.saturating_add(50_000) / 100_000;
    format!("{}.{}M", tenths / 10, tenths % 10)
}

impl Trend {
    pub fn text(&self) -> String {
        let mut lines = vec![format!(
            "Claude Code tokens per merged change on {}, by local day",
            self.onto
        )];
        for day in &self.days {
            let mut line = match &day.per_change {
                Some(p) => format!(
                    "{}: {} merged, {} tokens per change ({} uncached input, {} output)",
                    day.day,
                    day.merged,
                    millions(p.total),
                    millions(p.uncached_input),
                    millions(p.output)
                ),
                None => format!(
                    "{}: no merged change, {} tokens",
                    day.day,
                    millions(day.tokens.total)
                ),
            };
            if !day.process_changes.is_empty() {
                line.push_str(&format!(
                    "  [process change: {}]",
                    day.process_changes.join(", ")
                ));
            }
            lines.push(line);
        }
        let unread = if self.unread_lines > 0 {
            format!(
                " {} lines with a usage could not be read.",
                self.unread_lines
            )
        } else {
            String::new()
        };
        lines.push(format!(
            "Read the usage counts of {} messages in {} transcripts under {}; no prompts, code or credentials.{unread}",
            self.messages, self.files, self.transcripts
        ));
        lines.push("Confounders:".to_owned());
        lines.extend(CONFOUNDERS.iter().map(|text| format!("- {text}")));
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SLICE: &str = include_str!("../../tests/fixtures/tokens/claude-transcript-slice.jsonl");

    fn nov_25() -> i64 {
        crate::time::clock::days_from_civil(2026, 11, 25)
    }
    fn noon(day: i64) -> u64 {
        u64::try_from(day * DAY_MS + DAY_MS / 2).unwrap()
    }
    fn utc_day(at: u64) -> i64 {
        i64::try_from(at).unwrap_or(i64::MAX).div_euclid(DAY_MS)
    }
    fn tally(text: &str) -> Tally {
        let mut tally = Tally::default();
        tally.read_from(text.as_bytes()).unwrap();
        tally
    }

    #[test]
    fn recorded_slice_counts_each_message_once() {
        let tally = tally(SLICE);
        assert_eq!(tally.messages.len(), 4);
        assert_eq!(tally.unread_lines, 0);
        let merged = [
            Merge {
                at_ms: noon(nov_25()),
                process_files: vec![],
            },
            Merge {
                at_ms: noon(nov_25()) + 1,
                process_files: vec!["AGENTS.md".into()],
            },
            Merge {
                at_ms: noon(nov_25() + 1),
                process_files: vec![],
            },
        ];
        let days = trend(&tally, &merged, (nov_25() - 1, nov_25()), utc_day);
        assert_eq!(days.len(), 2);
        let day = &days[1];
        assert_eq!(day.day, "2026-11-25");
        assert_eq!(
            day.tokens,
            Tokens {
                total: 187_597,
                uncached_input: 61_997,
                output: 619
            }
        );
        assert_eq!(
            day.per_change,
            Some(Tokens {
                total: 93_798,
                uncached_input: 30_998,
                output: 309
            })
        );
        assert_eq!(day.process_changes, ["AGENTS.md"]);
        assert_eq!(days[0].merged, 0);
        assert_eq!(days[0].per_change, None);
    }

    #[test]
    fn file_order_and_a_resumed_copy_do_not_change_the_count() {
        let reversed: Vec<&str> = SLICE.lines().rev().collect();
        let twice = format!("{SLICE}{}\n", reversed.join("\n"));
        let window = (nov_25(), nov_25());
        let one = trend(&tally(SLICE), &[], window, utc_day);
        assert_eq!(one[0].tokens.total, 187_597);
        assert_eq!(trend(&tally(&twice), &[], window, utc_day), one);
    }

    #[test]
    fn unreadable_and_oversized_lines_are_counted_not_guessed() {
        let text = format!(
            "{{\"type\":\"assistant\",\"usage\":\n{{\"usage\":\"{}\"}}\n{{\"type\":\"user\",\"message\":{{\"usage\":{{\"output_tokens\":9}}}}}}\n",
            "x".repeat(LINE_LIMIT)
        );
        let tally = tally(&text);
        assert_eq!(tally.unread_lines, 2);
        assert!(tally.messages.is_empty());
    }

    #[test]
    fn log_records_mark_instruction_changes() {
        let log = "\x001795000002\0\x001795000000\0\nsrc/a.rs\0é/CLAUDE.md\0\
                   \x001795000001\0\n\n.claude/x\0src/AGENTS.mdx\0a\n/AGENTS.md\0.claude/settings.json\0";
        let found = merges(log.as_bytes()).unwrap();
        assert_eq!(found.len(), 3);
        assert!(found[0].process_files.is_empty());
        assert_eq!(found[0].at_ms, 1_795_000_002_000);
        assert_eq!(found[1].process_files, ["é/CLAUDE.md"]);
        assert_eq!(
            found[2].process_files,
            ["a\n/AGENTS.md", ".claude/settings.json"]
        );
        assert!(merges(b"").unwrap().is_empty());
        assert!(merges(b"\0not a time\0").is_err());
    }
}
