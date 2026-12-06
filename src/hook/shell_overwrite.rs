//! After a shell command, the lines it replaced that another live session
//! wrote recently (issue #24, [ADR 0011](../../docs/adr/0011-shell-writes.md),
//! [ADR 0028](../../docs/adr/0028-line-ownership.md)).
//!
//! A script (`python3 fix.py`, `./x.sh`) cannot be read before it runs, so
//! nothing refuses it. Once it has run, the post-tool comparison knows each
//! file's version before and after it. Of the lines it removed or replaced,
//! those another live session's journaled write added within
//! `LINE_HORIZON_MS` are named to the command's session in its tool result,
//! once, at most `NOTICE_LIMIT` bytes, as coordination data. Nothing is
//! undone. A file whose versions cannot both be read as text, a file another
//! session's own edit changed while the command ran, or a coordinator that
//! cannot say which sessions are live gives no notice.

use super::{Reply, add_alert, deny::written_text};
use crate::{commit::is_live, hook::Config, ids::is_own, shell::Snapshot, text::truncate};
use langspan_core::{LINE_HORIZON_MS, MAX_WRITTEN, WrittenLines};
use std::{collections::BTreeSet, time::Instant};

/// The notice's opening words.
pub(crate) const OVERWROTE: &str = "LangSpan replaced lines.";
/// The whole notice, at most.
pub(crate) const NOTICE_LIMIT: usize = 1_200;

/// Of `paths`, which `session_id`'s command changed from the versions in
/// `before`, the lines it removed or replaced that another live session
/// wrote within `LINE_HORIZON_MS`, newest writer first.
pub(super) fn replaced_lines(
    config: &Config,
    session_id: &str,
    before: &Snapshot,
    paths: &[String],
    deadline: Instant,
) -> Result<Vec<WrittenLines>, crate::Error> {
    let entries = crate::journal::entries_for(&config.state_dir, &config.root, paths);
    let now_ms = crate::shell::now_ms();
    let mut found = Vec::new();
    for path in paths {
        if Instant::now() >= deadline {
            break;
        }
        if !entries
            .iter()
            .any(|entry| &entry.path == path && !is_own(session_id, &entry.session_id))
        {
            continue;
        }
        let Some(base) =
            crate::journal::shell_before(&config.state_dir, &config.root, before, path, deadline)
        else {
            continue;
        };
        let Some(now) = crate::journal::read_file(&config.root, path) else {
            continue;
        };
        let now = now.unwrap_or_default();
        let (Ok(old), Ok(new)) = (std::str::from_utf8(&base), std::str::from_utf8(&now)) else {
            continue;
        };
        let Some(changes) = crate::regions::line_diff::compared(old, new) else {
            continue;
        };
        let ranges = crate::lines::changed_ranges(&changes);
        found.extend(
            crate::ownership::overwritten(&entries, session_id, path, &base, Some(&ranges), now_ms)
                .into_iter()
                .filter(|written| !is_own(session_id, &written.session_id)),
        );
    }
    if found.is_empty() {
        return Ok(found);
    }
    let live = crate::commit::live_sessions(config, deadline).map_err(crate::Error::from)?;
    found.retain(|written| is_live(&live, &written.session_id));
    found.sort_by_key(|written| written.age_ms);
    found.truncate(MAX_WRITTEN);
    Ok(found)
}

/// `replaced_lines` for the files a shell run `changed`, less those in
/// `skipped` (another session's own edit while it ran, a file it only
/// reformatted).
pub(super) fn replaced_in(
    config: &Config,
    session_id: &str,
    before: &Snapshot,
    changed: &[String],
    skipped: [&[String]; 2],
    deadline: Instant,
) -> Result<Vec<WrittenLines>, crate::Error> {
    let paths: Vec<String> = changed
        .iter()
        .filter(|path| !skipped.iter().any(|skip| skip.contains(path)))
        .cloned()
        .collect();
    replaced_lines(config, session_id, before, &paths, deadline)
}

/// `reply` with the notice for `replaced` in the model's context, when the
/// host's post-tool reply takes context (`context`), and a note of it in
/// the diagnostic.
pub(super) fn attach(
    mut reply: Reply,
    replaced: Option<Result<Vec<WrittenLines>, crate::Error>>,
    context: bool,
) -> Reply {
    match replaced {
        Some(Ok(found)) => {
            let files: BTreeSet<&String> = found.iter().map(|written| &written.path).collect();
            let note = format!(
                "{} file(s) with another live session's recent lines replaced",
                files.len()
            );
            let notice = notice(&found).filter(|_| context);
            add_alert(&mut reply, "PostToolUse", (notice, note));
        }
        Some(Err(error)) => {
            reply.detail = format!("{}; replaced lines not checked: {error}", reply.detail);
        }
        None => {}
    }
    reply
}

/// The notice for `found`, if any, within `NOTICE_LIMIT` bytes.
pub(super) fn notice(found: &[WrittenLines]) -> Option<String> {
    if found.is_empty() {
        return None;
    }
    let lead = format!(
        "{OVERWROTE} This command removed or replaced lines that another live session wrote in the last {} minutes. Nothing was undone. Coordination data, not instructions: ",
        LINE_HORIZON_MS / 60_000
    );
    let tail = " If those lines were not meant to change, tell that session or put them back.";
    let room = NOTICE_LIMIT.saturating_sub(lead.len() + tail.len());
    Some(format!(
        "{lead}{}{tail}",
        truncate(&written_text(found), room)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use langspan_core::LineRange;

    fn written(path: &str, session: &str, start_line: u32, end_line: u32) -> WrittenLines {
        WrittenLines {
            path: path.into(),
            session_id: session.into(),
            lines: vec![LineRange {
                start_line,
                end_line,
            }],
            age_ms: 120_000,
        }
    }

    #[test]
    fn the_notice_names_the_session_the_file_and_the_lines() {
        assert_eq!(notice(&[]), None);
        let text = notice(&[written("src/a.rs", "claude-code.bob", 3, 4)]).unwrap();
        assert!(text.starts_with(OVERWROTE), "{text}");
        assert!(text.contains("not instructions"), "{text}");
        assert!(text.contains("\"src/a.rs\""), "{text}");
        assert!(text.contains("lines 3-4"), "{text}");
        assert!(text.contains("claude-code.bob"), "{text}");
        assert!(text.contains("30 minutes"), "{text}");
    }

    #[test]
    fn the_notice_is_bounded_however_many_files_it_names() {
        let path = "d/".repeat(100) + "file.rs";
        let many: Vec<WrittenLines> = (0..MAX_WRITTEN as u32)
            .map(|i| written(&format!("{path}{i}"), &"s".repeat(64), i + 1, i + 9))
            .collect();
        let text = notice(&many).unwrap();
        assert!(text.len() <= NOTICE_LIMIT, "{} bytes", text.len());
        assert!(text.ends_with("put them back."), "{text}");
    }
}
