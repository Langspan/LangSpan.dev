//! LangSpan's block of shell hooks in a Hermes agent profile's
//! `config.yaml` ([ADR 0053](../../docs/adr/0053-hermes-agent-adapter.md)).
//!
//! The block is a top-level `hooks:` mapping between two comment lines,
//! which YAML ignores, appended to the file. The owner's YAML is never
//! parsed or merged: a file that already has its own top-level `hooks:` key,
//! or whose shape an appended mapping would not join, is refused with the
//! entries to add by hand. Removing the block restores the earlier bytes.

use super::{HOST_TIMEOUT_SECONDS, UserRegistration, Vendor};

const BEGIN: &str = "# langspan:begin";
const END: &str = "# langspan:end";
const NOTE: &str = " (LangSpan's Hermes agent hooks, ADR 0053; `langspan uninstall --hosts hermes --apply` removes this block)";
/// Each event's matcher; the host matches tool names whole (`re.fullmatch`).
const ENTRIES: [(&str, Option<&str>); 4] = [
    ("pre_tool_call", Some("write_file|patch|terminal")),
    (
        "post_tool_call",
        Some("write_file|patch|terminal|read_file|search_files"),
    ),
    ("pre_llm_call", None),
    ("on_session_finalize", None),
];

/// The block for this registration, its trailing newline included. A
/// command is a JSON string, which YAML reads as a double-quoted scalar.
fn block(registration: &UserRegistration) -> String {
    let command = serde_json::Value::from(registration.command_body(Vendor::Hermes, None));
    let mut text = format!("{BEGIN}{NOTE}\nhooks:\n");
    for (event, matcher) in ENTRIES {
        text.push_str(&format!("  {event}:\n"));
        let mut lead = "    - ";
        if let Some(matcher) = matcher {
            text.push_str(&format!("{lead}matcher: \"{matcher}\"\n"));
            lead = "      ";
        }
        text.push_str(&format!(
            "{lead}command: {command}\n      timeout: {HOST_TIMEOUT_SECONDS}\n"
        ));
    }
    text.push_str(END);
    text.push('\n');
    text
}

/// What the file holds of LangSpan's: its block's line range, if any.
fn find(text: &str) -> Result<Option<(usize, usize)>, crate::Error> {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let at = |marker: &str| -> Vec<usize> {
        (0..lines.len())
            .filter(|&i| {
                lines
                    .get(i)
                    .is_some_and(|line| line.trim_end().starts_with(marker))
            })
            .collect()
    };
    match (at(BEGIN).as_slice(), at(END).as_slice()) {
        ([], []) => Ok(None),
        ([begin], [end]) if begin < end => Ok(Some((*begin, *end))),
        _ => Err(format!(
            "it holds a broken or repeated LangSpan block (lines starting {BEGIN} or {END}); fix or remove them by hand"
        ).into()),
    }
}

/// The file's text with LangSpan's block taken out, and whether it had one.
fn without_block(text: &str) -> Result<(String, bool), crate::Error> {
    let Some((begin, end)) = find(text)? else {
        return Ok((text.to_owned(), false));
    };
    let kept: String = text
        .split_inclusive('\n')
        .enumerate()
        .filter(|(i, _)| *i < begin || *i > end)
        .map(|(_, line)| line)
        .collect();
    Ok((kept, true))
}

/// The file after install (`Some` registration) or removal (`None`), from
/// its current text (`None`: no file). Removal of a file holding no block
/// changes nothing.
pub(crate) fn plan(
    existing: Option<&str>,
    registration: Option<&UserRegistration>,
) -> Result<String, crate::Error> {
    let (owner, _) = without_block(existing.unwrap_or_default())?;
    let Some(registration) = registration else {
        return Ok(owner);
    };
    let block = block(registration);
    let by_hand = || format!("add LangSpan's entries to it by hand:\n{block}");
    if !owner.is_empty() && !owner.ends_with('\n') {
        return Err("it does not end with a newline; add one, then run this again".into());
    }
    let content: Vec<&str> = owner
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    if content
        .first()
        .is_some_and(|line| line.starts_with(['{', '[']))
    {
        return Err(format!("its top level is not a block mapping; {}", by_hand()).into());
    }
    // A document marker anywhere but at the start: the block would join the
    // last document, which the host does not read.
    let marker = |line: &&str| *line == "..." || *line == "---" || line.starts_with("--- ");
    if content.iter().skip(1).any(marker) || content.first() == Some(&"...") {
        return Err(format!("it holds more than one YAML document; {}", by_hand()).into());
    }
    if owner.lines().any(|line| {
        line.strip_prefix("hooks")
            .is_some_and(|rest| rest.trim_start().starts_with(':'))
    }) {
        return Err(format!("it has its own top-level `hooks:` key; {}", by_hand()).into());
    }
    Ok(owner + &block)
}

/// LangSpan's block in the file as it stands, if it has one.
pub(crate) fn installed(text: &str) -> Result<Option<String>, crate::Error> {
    Ok(find(text)?.map(|(begin, end)| {
        text.split_inclusive('\n')
            .skip(begin)
            .take(end - begin + 1)
            .collect()
    }))
}

/// Whether a block's commands use `state_dir`, as a command's JSON string
/// writes it.
pub(crate) fn names_state_dir(block: &str, state_dir: &std::path::Path) -> bool {
    let words = format!("--state-dir {}", super::quote(&state_dir.to_string_lossy()));
    let json = serde_json::Value::from(words).to_string();
    block.contains(json.trim_matches('"'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hosts::port::Presence;
    use std::path::PathBuf;

    fn registration(state: &str) -> UserRegistration {
        UserRegistration {
            executable: PathBuf::from("/opt/lang span/langspan"),
            state_dir: PathBuf::from(state),
            share_prompt: true,
            presence: Presence {
                shown: true,
                minutes: None,
            },
            outline_reads: false,
            usage: false,
        }
    }

    #[test]
    fn the_block_names_each_event_once_with_a_quoted_command() {
        let text = block(&registration("/s/it's"));
        assert!(text.starts_with(BEGIN) && text.ends_with(&format!("{END}\n")));
        for (event, _) in ENTRIES {
            assert_eq!(
                text.matches(&format!("\n  {event}:\n")).count(),
                1,
                "{text}"
            );
        }
        assert_eq!(text.matches("timeout: 5").count(), 4);
        // The shell quoting `shlex.split` reads, inside a JSON string, whose
        // `\\` YAML's double-quoted scalar reads as one backslash.
        assert!(
            text.contains(
                r#"command: "'/opt/lang span/langspan' hook hermes --state-dir '/s/it'\\''s'""#
            ),
            "{text}"
        );
    }

    #[test]
    fn install_appends_once_and_removal_restores_the_owners_bytes() {
        let r = registration("/s");
        let owner = "model: x\n# a comment\nmcp_servers:\n  a: {}\n";
        let installed = plan(Some(owner), Some(&r)).unwrap();
        assert_eq!(installed, format!("{owner}{}", block(&r)));
        assert_eq!(plan(Some(&installed), Some(&r)).unwrap(), installed);
        let found = super::installed(&installed).unwrap().unwrap();
        assert_eq!(found, block(&r));
        assert!(names_state_dir(&found, std::path::Path::new("/s")));
        assert!(!names_state_dir(&found, std::path::Path::new("/t")));
        let quoted = block(&registration("/s/it's"));
        assert!(names_state_dir(&quoted, std::path::Path::new("/s/it's")));
        assert_eq!(super::installed(owner).unwrap(), None);
        // Another state directory replaces the block in place.
        let moved = plan(Some(&installed), Some(&registration("/t"))).unwrap();
        assert_eq!(moved, format!("{owner}{}", block(&registration("/t"))));
        assert_eq!(plan(Some(&installed), None).unwrap(), owner);
        assert_eq!(plan(Some(owner), None).unwrap(), owner);
        // A file LangSpan created holds nothing once the block is gone.
        let created = plan(None, Some(&r)).unwrap();
        assert_eq!(created, block(&r));
        assert_eq!(plan(Some(&created), None).unwrap(), "");
    }

    #[test]
    fn a_file_an_appended_block_would_not_join_is_refused_with_the_entries() {
        let r = registration("/s");
        for (owner, why) in [
            ("hooks:\n  pre_tool_call: []\n", "own top-level `hooks:`"),
            ("hooks :\n", "own top-level `hooks:`"),
            ("{model: x}\n", "not a block mapping"),
            (
                "model: x\n---\nother: y\n---\n",
                "more than one YAML document",
            ),
            ("model: x", "newline"),
        ] {
            let error = plan(Some(owner), Some(&r)).unwrap_err().to_string();
            assert!(error.contains(why), "{owner:?}: {error}");
        }
        // A nested `hooks:` is the owner's own and is not a clash.
        assert!(plan(Some("plugins:\n  hooks: {}\n"), Some(&r)).is_ok());
        let error = plan(Some("hooks:\n  x: []\n"), Some(&r))
            .unwrap_err()
            .to_string();
        assert!(error.contains(&block(&r)), "{error}");
        for broken in [
            format!("{BEGIN}\nhooks: {{}}\n"),
            format!("{END}\n{BEGIN}\n"),
            format!("{}{}", block(&r), block(&r)),
        ] {
            assert!(
                plan(Some(&broken), None)
                    .unwrap_err()
                    .to_string()
                    .contains("broken or repeated")
            );
            assert!(super::installed(&broken).is_err());
        }
    }
}
