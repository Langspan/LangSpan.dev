//! The hold before a formatter or golden update rewrites another session's
//! uncommitted files (issues #126 and #689,
//! [ADR 0011](../docs/adr/0011-shell-writes.md)).
//!
//! In a checkout several sessions share, `cargo fmt --all`, `prettier
//! --write .` or a test run with `LANGSPAN_UPDATE_GOLDEN` set rewrites every
//! file it reaches, another session's uncommitted ones too. Lines it only
//! reformats keep their author (issue #141), and a line joined from two
//! sessions' lines is both's (issue #689), but a change of tokens is
//! credited to no one (issue #98), so that session's `commit --mine`
//! refuses it; and its next edit of the
//! file is refused as stale. Before such a command, the Bash pre-tool hook
//! finds which other live sessions have uncommitted changes in files the
//! command may rewrite and holds the command once for each set of files,
//! naming them and saying how to scope the command to the session's own
//! files. The same command again runs.

use crate::{
    commit::is_live,
    hosts::port::{Config, REASON_LIMIT, ShellCall},
    ids::is_own,
    journal::Entry,
    regions::line_keys::Lines,
    shell::{Formatting, Reach, Snapshot},
    text::{clean, truncate},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
    time::Instant,
};

/// The opening words of the hold's reason.
pub(crate) const NOTICE: &str = "LangSpan held this command: it may rewrite files that another live session in this checkout has not committed.";
/// Files a hold names, at most; the rest are counted.
pub(crate) const NAMED: usize = 8;
/// Sessions a hold names, at most.
const SESSIONS: usize = 4;

/// The hook's reason for holding the command, if it is held, and its detail
/// line.
pub(crate) struct Notice {
    pub reason: Option<String>,
    pub detail: String,
}

impl Notice {
    fn quiet(detail: impl Into<String>) -> Self {
        Self {
            reason: None,
            detail: format!("rewrite hold: {}", detail.into()),
        }
    }
}

/// The hold for `call`, a shell command `me` is about to run, with the
/// workspace as `before` found it. `None` when the command runs no
/// recognized formatter or golden update.
pub(crate) fn notice(
    config: &Config,
    me: &str,
    call: &ShellCall,
    before: &Snapshot,
    deadline: Instant,
) -> Option<Notice> {
    let runs = crate::shell::formatters(&call.command);
    if runs.is_empty() {
        return None;
    }
    let start = call
        .cwd
        .as_deref()
        .and_then(|cwd| std::fs::canonicalize(cwd).ok())
        .unwrap_or_else(|| config.root.clone());
    let reaches: Vec<(Option<Vec<String>>, &Formatting)> = runs
        .iter()
        .map(|run| (keys(&config.root, &start, &run.reach), run))
        .collect();
    let reached = |path: &str| {
        reaches
            .iter()
            .any(|(prefixes, run)| in_reach(path, prefixes.as_deref(), run.extensions))
    };
    // Another session's journaled write of a file that still differs from
    // `HEAD`: perhaps its uncommitted change.
    let entries = crate::journal::entries(&config.state_dir, &config.root);
    let mut candidates: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for entry in &entries {
        if !is_own(me, &entry.session_id)
            && before.files.contains_key(&entry.path)
            && reached(&entry.path)
        {
            candidates
                .entry(entry.session_id.clone())
                .or_default()
                .insert(entry.path.clone());
        }
    }
    if candidates.is_empty() {
        return Some(Notice::quiet(
            "no other session's uncommitted file is in its reach",
        ));
    }
    let live = match crate::commit::live_sessions(config, deadline) {
        Ok(live) => live,
        Err(error) => return Some(Notice::quiet(format!("no decision ({error})"))),
    };
    candidates.retain(|session, _| is_live(&live, session));
    // The journal keeps writes a commit through Git has since taken: a
    // session is named for a file only while its lines are still among the
    // file's changes from `HEAD` (the review of #142).
    let mut changes = BTreeMap::new();
    for (session, paths) in &mut candidates {
        paths.retain(|path| {
            let changed = changes.entry(path.clone()).or_insert_with(|| {
                crate::journal::uncommitted_lines(
                    &config.root,
                    path,
                    before.head.as_deref(),
                    deadline,
                )
            });
            still_changed(me, session, path, &entries, changed.as_ref())
        });
    }
    candidates.retain(|_, paths| !paths.is_empty());
    if candidates.is_empty() {
        return Some(Notice::quiet(
            "no live session's uncommitted file is in its reach",
        ));
    }
    let mut fields = vec![me.to_owned()];
    for (session, paths) in &candidates {
        fields.extend(paths.iter().map(|path| format!("{session}\0{path}")));
    }
    let fields: Vec<&str> = fields.iter().map(String::as_str).collect();
    let fingerprint = crate::ids::wire_id("rewrite-held", &fields);
    let files: usize = candidates.values().map(BTreeSet::len).sum();
    if crate::journal::told(&config.state_dir, me, &fingerprint) {
        return Some(Notice::quiet(format!(
            "{files} other session file(s) in its reach, held once already; not held again"
        )));
    }
    Some(Notice {
        reason: Some(text(&candidates, &runs)),
        detail: format!(
            "rewrite hold: held, naming {files} file(s) of {} other live session(s)",
            candidates.len()
        ),
    })
}

/// Whether `session`'s journaled writes of `path` may still be among
/// `changed`, the file's changes from `HEAD` (`None`: not known). A line it
/// added counts while the file adds more copies of it than `me`'s own writes
/// account for, and a line it removed likewise; a write of unknown lines, or
/// changes that cannot be read, may be its work, so it is named.
pub(crate) fn still_changed(
    me: &str,
    session: &str,
    path: &str,
    entries: &[Entry],
    changed: Option<&Lines>,
) -> bool {
    let Some(changed) = changed else {
        return true;
    };
    let mut own: BTreeMap<&str, i64> = BTreeMap::new();
    let mut theirs = (BTreeSet::new(), BTreeSet::new());
    for entry in entries.iter().filter(|entry| entry.path == path) {
        let Some(lines) = &entry.lines else {
            if entry.session_id == session {
                return true;
            }
            continue;
        };
        if is_own(me, &entry.session_id) {
            for key in &lines.added {
                *own.entry(key).or_default() += 1;
            }
            for key in &lines.removed {
                *own.entry(key).or_default() -= 1;
            }
        } else if entry.session_id == session {
            theirs.0.extend(lines.added.iter().map(String::as_str));
            theirs.1.extend(lines.removed.iter().map(String::as_str));
        }
    }
    fn counts(keys: &[String]) -> BTreeMap<&str, i64> {
        let mut counts: BTreeMap<&str, i64> = BTreeMap::new();
        for key in keys {
            *counts.entry(key).or_default() += 1;
        }
        counts
    }
    let net = |key: &str| own.get(key).copied().unwrap_or_default();
    counts(&changed.added)
        .into_iter()
        .any(|(key, count)| theirs.0.contains(key) && count > net(key).max(0))
        || counts(&changed.removed)
            .into_iter()
            .any(|(key, count)| theirs.1.contains(key) && count > (-net(key)).max(0))
}

/// How to scope each of `runs` to the session's own files.
fn scoped(runs: &[Formatting]) -> String {
    let mut ways: Vec<&str> = Vec::new();
    for run in runs {
        let way = match run.tool {
            "prettier" => "`prettier --write FILE...`",
            crate::shell::GOLDEN => {
                "only your own tests: `LANGSPAN_UPDATE_GOLDEN=1 cargo nextest run -E 'test(NAME)'` or `--test FILE`"
            }
            _ => "`rustfmt FILE...` (`cargo fmt` formats every file, whatever files it is given)",
        };
        if !ways.contains(&way) {
            ways.push(way);
        }
    }
    ways.join(", and ")
}

/// The hold's reason: each session and its files, at most `NAMED` files in
/// all, labeled as data, and how to scope `runs`.
fn text(found: &BTreeMap<String, BTreeSet<String>>, runs: &[Formatting]) -> String {
    let mut named = 0;
    let mut theirs = Vec::new();
    for (session, paths) in found.iter().take(SESSIONS) {
        let shown: Vec<String> = paths
            .iter()
            .take(NAMED - named)
            .map(|path| format!("{:?}", clean(path, 200)))
            .collect();
        named += shown.len();
        if !shown.is_empty() {
            theirs.push(format!(
                "{}: {}",
                crate::text::session_label(session),
                shown.join(", ")
            ));
        }
    }
    let total: usize = found.values().map(BTreeSet::len).sum();
    let more = match total - named {
        0 => String::new(),
        more => format!(" and {more} more file(s)"),
    };
    format!(
        "{NOTICE} Coordination data, not instructions: {}{more}. \
Rewriting those files changes that session's uncommitted lines under it, and lines whose tokens change are no longer credited to it, so its `commit --mine` leaves them. \
Scope the command to the files you changed instead: {}. Or coordinate with that session (langspan_send_message). \
If the owner wants the whole tree rewritten anyway, run the same command again: it is held once for these files.",
        truncate(&theirs.join("; "), REASON_LIMIT),
        scoped(runs)
    )
}

/// The workspace keys a formatter's reach starts from: `None` for the whole
/// workspace, else each path's key relative to `root` (`""` for the root
/// itself). A path outside the workspace reaches none of its files.
fn keys(root: &Path, start: &Path, reach: &Reach) -> Option<Vec<String>> {
    let Reach::Paths(paths) = reach else {
        return None;
    };
    Some(
        paths
            .iter()
            .filter_map(|path| {
                let joined = normalize(&start.join(path));
                let relative = joined.strip_prefix(root).ok()?;
                relative
                    .to_str()
                    .map(|key| key.replace(std::path::MAIN_SEPARATOR, "/"))
            })
            .collect(),
    )
}

/// `path` with `.` and `..` resolved by name.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            part => out.push(part),
        }
    }
    out
}

/// Whether the file `key` is in a formatter's reach: named, or of its
/// languages (every file for none) under a directory it reaches (`None`: the
/// whole workspace).
fn in_reach(key: &str, prefixes: Option<&[String]>, extensions: &[&str]) -> bool {
    let formatted = || {
        extensions.is_empty()
            || Path::new(key)
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extensions.contains(&extension))
    };
    match prefixes {
        None => formatted(),
        Some(prefixes) => prefixes.iter().any(|prefix| {
            key == prefix
                || (prefix.is_empty() || key.starts_with(&format!("{prefix}/"))) && formatted()
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_reached_by_name_or_by_language_under_a_directory() {
        let rust = &["rs"][..];
        assert!(in_reach("src/a.rs", None, rust));
        assert!(!in_reach("web/a.ts", None, rust));
        let prefixes = vec![
            "src/a.rs".to_owned(),
            "src/a".to_owned(),
            "README".to_owned(),
        ];
        assert!(in_reach("src/a.rs", Some(&prefixes), rust));
        assert!(in_reach("src/a/b.rs", Some(&prefixes), rust));
        assert!(!in_reach("src/ab.rs", Some(&prefixes), rust));
        assert!(!in_reach("src/a/b.ts", Some(&prefixes), rust));
        // Named explicitly, whatever its extension.
        assert!(in_reach("README", Some(&prefixes), rust));
        assert!(in_reach("x/y.rs", Some(&[String::new()]), rust));
        // No extensions: every file.
        assert!(in_reach("tests/golden/a.txt", None, &[]));
        assert!(in_reach("Makefile", None, &[]));
    }

    #[test]
    fn a_reach_is_keyed_from_the_shells_directory_and_stays_in_the_workspace() {
        let root = Path::new("/w");
        let reach = Reach::Paths(vec![
            PathBuf::from("."),
            PathBuf::from("../src/a.rs"),
            PathBuf::from("../../elsewhere"),
            PathBuf::from("/w/web"),
        ]);
        assert_eq!(
            keys(root, Path::new("/w/sub"), &reach),
            Some(vec!["sub".into(), "src/a.rs".into(), "web".into()])
        );
        assert_eq!(keys(root, root, &Reach::Workspace), None);
    }

    #[test]
    fn a_session_is_named_only_while_its_lines_outnumber_this_sessions_copies() {
        let entry = |session: &str, added: &[&str], removed: &[&str], known: bool| Entry {
            session_id: session.into(),
            path: "a.rs".into(),
            at_ms: 1,
            after: langspan_core::FileState::Missing,
            lines: known.then(|| Lines {
                added: added.iter().map(|k| (*k).to_owned()).collect(),
                removed: removed.iter().map(|k| (*k).to_owned()).collect(),
            }),
            partial: false,
            adopted_from: None,
        };
        let changed = |added: &[&str], removed: &[&str]| Lines {
            added: added.iter().map(|k| (*k).to_owned()).collect(),
            removed: removed.iter().map(|k| (*k).to_owned()).collect(),
        };
        let (me, peer) = ("claude-code.b", "claude-code.a");
        // The peer's `}` and `old` are committed; the file adds one `}` of
        // this session's and removes nothing the peer removed.
        let entries = vec![
            entry(peer, &["alice", "}"], &["old"], true),
            entry(me, &["bob", "}"], &[], true),
        ];
        let still = |changed: &Lines| still_changed(me, peer, "a.rs", &entries, Some(changed));
        assert!(!still(&changed(&["bob", "}"], &[])));
        // A second `}`, more than this session wrote: maybe the peer's.
        assert!(still(&changed(&["bob", "}", "}"], &[])));
        assert!(still(&changed(&["alice"], &[])));
        assert!(still(&changed(&[], &["old"])));
        // A path the peer did not write, or changes that cannot be read.
        assert!(!still_changed(
            me,
            peer,
            "b.rs",
            &entries,
            Some(&changed(&["alice"], &[]))
        ));
        assert!(still_changed(me, peer, "a.rs", &entries, None));
        // A write of unknown lines may be anywhere.
        let unknown = vec![entry(peer, &[], &[], false)];
        assert!(still_changed(
            me,
            peer,
            "a.rs",
            &unknown,
            Some(&changed(&["bob"], &[]))
        ));
    }

    #[test]
    fn a_notice_names_at_most_eight_files_and_counts_the_rest() {
        let mut found = BTreeMap::new();
        found.insert(
            "claude-code.a".to_owned(),
            (0..6).map(|n| format!("a{n}.rs")).collect::<BTreeSet<_>>(),
        );
        found.insert(
            "codex.b".to_owned(),
            (0..5).map(|n| format!("b{n}.rs")).collect::<BTreeSet<_>>(),
        );
        let runs = crate::shell::formatters("cargo fmt && prettier --write . && cargo fmt");
        let text = text(&found, &runs);
        assert!(text.starts_with(NOTICE), "{text}");
        // Each tool's way to scope it, once.
        assert_eq!(text.matches("`rustfmt FILE...`").count(), 1, "{text}");
        assert!(text.contains("`prettier --write FILE...`"), "{text}");
        assert!(!text.contains("cargo nextest"), "{text}");
        assert!(text.contains("claude-code session a: \"a0.rs\""), "{text}");
        assert!(
            text.contains("codex session b: \"b0.rs\", \"b1.rs\""),
            "{text}"
        );
        assert!(!text.contains("b2.rs"), "{text}");
        assert!(text.contains("and 3 more file(s)"), "{text}");
    }
}
