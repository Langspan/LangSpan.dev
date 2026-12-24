//! Notes.

use langspan_core::Recall;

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
