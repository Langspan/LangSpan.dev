//! `langspan check --mine`: a command on a tree of one session's lines.

use std::collections::BTreeMap;

pub(crate) fn unique(kind: &str, fields: &[&str]) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
        .to_string();
    let mut all = fields.to_vec();
    all.push(&now);
    langspan::hook::wire_id(kind, &all)
}

/// `check --mine`: one command against this session's lines alone.
pub(crate) fn mine(
    state_dir: &std::path::Path,
    rest: &[&str],
    command: &[String],
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    if json {
        return Err("option --json is not valid for this command".into());
    }
    if let Some(word) = rest.first() {
        return Err(format!(
            "argument {word} is not valid for langspan check --mine [--session ID] [--root DIR] -- COMMAND..."
        )
        .into());
    }
    let root = crate::local::root_dir(options)?;
    let session = options.remove("--session");
    let session = langspan::ownership::commit::running_session(state_dir, &root, session)?;
    langspan::ownership::commit::check_mine(state_dir, &root, session.named()?.0, command)
}
