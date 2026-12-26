use crate::{
    CoreError, FileState, LINE_HORIZON_MS, MAX_REGION_LINE, MAX_WRITTEN, MAX_WRITTEN_RANGES,
    ObservedFile, Session, State, WrittenLines, error, finished, known_version, validate_id,
};

pub(crate) fn validate_overwrites(
    overwrites: &[WrittenLines],
    paths: &[String],
) -> Result<(), CoreError> {
    let invalid = |message: &str| Err(error("invalid_overwrites", message));
    if overwrites.len() > MAX_WRITTEN {
        return invalid("An admission can name at most 64 written-lines entries");
    }
    for entry in overwrites {
        if paths.binary_search(&entry.path).is_err() {
            return invalid("Written lines name a path this admission does not request");
        }
        validate_id(&entry.session_id, "writer session ID")?;
        if entry.lines.len() > MAX_WRITTEN_RANGES {
            return invalid("Written lines are at most 32 ranges per entry");
        }
        let mut previous = 0;
        for range in &entry.lines {
            if range.start_line <= previous
                || range.start_line > range.end_line
                || range.end_line > MAX_REGION_LINE
            {
                return invalid(
                    "Written line ranges are one-based, ordered, disjoint and at most 2000000",
                );
            }
            previous = range.end_line;
        }
    }
    Ok(())
}

fn live_writer(state: &State, session_id: &str) -> bool {
    state.sessions.contains_key(session_id) && !finished(state, session_id)
}

pub(crate) fn unread_lines(
    state: &State,
    session: &Session,
    base: &[ObservedFile],
    overwrites: &[WrittenLines],
) -> Vec<WrittenLines> {
    overwrites
        .iter()
        .filter(|entry| {
            base.iter().any(|file| {
                file.path == entry.path && matches!(file.state, FileState::Present { .. })
            }) && known_version(state, &session.session_id, &entry.path).is_none()
                && entry.session_id != session.session_id
                && entry.age_ms <= LINE_HORIZON_MS
                && live_writer(state, &entry.session_id)
        })
        .cloned()
        .collect()
}
