//! Notes and interface history.

use super::ago;
use langspan_core::{History, Recall};

pub(super) fn print_recall(recall: &Recall) -> Result<(), crate::Error> {
    if recall.notes.is_empty() {
        println!(
            "No held note in {} holds every word of {}.",
            recall.workspace_id,
            serde_json::to_string(&recall.query)?
        );
    }
    for note in &recall.notes {
        println!(
            "Remembered ({}{}): {}{}",
            note.note_id,
            note.author
                .as_ref()
                .map(|author| format!(", by {author}"))
                .unwrap_or_default(),
            serde_json::to_string(&note.text)?,
            if note.anchor.is_some() || !note.tags.is_empty() {
                crate::briefing::render::about_note(
                    &note.paths,
                    note.anchor.as_ref(),
                    note.anchor_state,
                    &note.tags,
                )
            } else if note.paths.is_empty() {
                String::new()
            } else {
                format!(" about {:?}", note.paths)
            }
        );
    }
    if recall.truncated {
        println!("(More notes match; raise --limit, up to 50, or narrow the query.)");
    }
    Ok(())
}

pub(super) fn print_history(history: &History) -> Result<(), crate::Error> {
    if history.entries.is_empty() {
        println!(
            "No interface change to a definition named {} is recorded in {}.",
            serde_json::to_string(&history.name)?,
            history.workspace_id
        );
    }
    let quoted = |text: &Option<String>| serde_json::to_string(text.as_deref().unwrap_or_default());
    for entry in &history.entries {
        let what = match entry.change.as_str() {
            "added" => format!("{} {} added", entry.kind, quoted(&entry.after)?),
            "removed" if entry.before.is_some() => {
                format!(
                    "{} {} removed or renamed",
                    entry.kind,
                    quoted(&entry.before)?
                )
            }
            "removed" => format!("{} removed or renamed", entry.kind),
            "renamed" if entry.before_path.is_some() => format!(
                "{} {} moved with its file from {}",
                entry.kind,
                quoted(&entry.after)?,
                quoted(&entry.before_path)?
            ),
            "renamed" => format!(
                "{} renamed from {} to {}{}",
                entry.kind,
                quoted(&entry.before)?,
                quoted(&entry.after)?,
                langspan_core::rename_evidence_words(entry.evidence.as_deref())
            ),
            "definition_added" => {
                format!("{} definition {} added", entry.kind, quoted(&entry.after)?)
            }
            "definition_removed" => {
                format!(
                    "{} definition {} removed",
                    entry.kind,
                    quoted(&entry.before)?
                )
            }
            _ => format!(
                "{} signature changed from {} to {}",
                entry.kind,
                quoted(&entry.before)?,
                quoted(&entry.after)?
            ),
        };
        println!(
            "seq {}, {}: {} {what}{}{}{}",
            entry.seq,
            entry.age_ms.map_or_else(|| "age unknown".into(), ago),
            serde_json::to_string(&entry.path)?,
            entry
                .by_session
                .as_ref()
                .map(|session| format!(" by session {session}"))
                .unwrap_or_default(),
            if entry.reverted {
                " (reverted: back to an earlier signature)"
            } else {
                ""
            },
            match &entry.task {
                Some(task) => format!("; task: {}", serde_json::to_string(task)?),
                None => String::new(),
            }
        );
        for note in &entry.notes {
            println!(
                "  note ({}{}): {}",
                note.note_id,
                note.author
                    .as_ref()
                    .map(|author| format!(", by {author}"))
                    .unwrap_or_default(),
                serde_json::to_string(&note.text)?
            );
        }
        for message in &entry.messages {
            println!(
                "  message ({}, from {}): {}",
                message.message_id,
                message
                    .from
                    .as_deref()
                    .unwrap_or(crate::shell::sender::unnamed(
                        &message.message_id,
                        &message.sender_source
                    )),
                serde_json::to_string(&message.text)?
            );
        }
    }
    if let Some(next) = history.next_seq {
        println!("(More is recorded; ask again with --before {next}.)");
    }
    println!("Sessions are the last reported editors of the file, not proof of authorship.");
    Ok(())
}
