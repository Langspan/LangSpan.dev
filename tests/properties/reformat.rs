//! Properties of `reformat::authors` and the tokens it compares (issues
//! #98, #124, #141 and #158). Compiled into the library's tests from
//! `src/ownership/reformat.rs`, as the module is private to the crate.
//!
//! - A rewrite that keeps every token in order (a formatter's) is credited to
//!   the authors of the lines it replaces, never to the session whose command
//!   ran the formatter for lines it didn't write, whether or not another
//!   session's command ran meanwhile (#98, #124, #141). Lines in `HEAD` are
//!   the command's session's only when no other command overlapped.
//! - In Python a logical line's indentation is a token: re-indenting it is
//!   not a reformat, while re-wrapping a call inside its parentheses is
//!   (#158).

use super::*;
use crate::text::source_tokens::tokens;
use proptest::prelude::*;
use std::collections::BTreeSet;

// Each property module of the library loads its own copy.
#[allow(dead_code, clippy::duplicate_mod)]
#[path = "generators.rs"]
mod generators;

use generators as g;

const ME: &str = "me";

fn config() -> ProptestConfig {
    g::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/reformat.txt"
        ),
        128,
    )
}

/// A file of lines built from distinct words, each line with its author
/// (`None`: in `HEAD`), and the same words laid out again: other line breaks
/// and indentation, every word kept in order.
#[derive(Debug, Clone)]
struct Relayout {
    before: Vec<(Option<&'static str>, String)>,
    after: String,
}

fn relayout() -> impl Strategy<Value = Relayout> {
    let author = prop_oneof![1 => Just(None), 3 => g::session().prop_map(Some)];
    // Per line: how many words, its indentation and its author.
    let line = (1_usize..5, 0_usize..3, author);
    prop::collection::vec(line, 1..8).prop_flat_map(|lines| {
        let total: usize = lines.iter().map(|(len, _, _)| len).sum();
        let breaks = prop::collection::vec(any::<bool>(), total.saturating_sub(1));
        let indents = prop::collection::vec(0_usize..3, total);
        (Just(lines), breaks, indents).prop_map(|(lines, breaks, indents)| {
            let mut next = 0;
            let mut before = Vec::new();
            for (len, indent, author) in lines {
                let words: Vec<String> = (next..next + len).map(g::word).collect();
                next += len;
                before.push((
                    author,
                    format!("{}{}\n", "    ".repeat(indent), words.join(" ")),
                ));
            }
            let mut after = "    ".repeat(indents[0]);
            for index in 0..next {
                after.push_str(&g::word(index));
                if index + 1 == next {
                    after.push('\n');
                } else if breaks[index] {
                    after.push('\n');
                    after.push_str(&"    ".repeat(indents[index + 1]));
                } else {
                    after.push(' ');
                }
            }
            Relayout { before, after }
        })
    })
}

fn language() -> impl Strategy<Value = Language> {
    prop::sample::select(
        &[
            Language::Rust,
            Language::Script,
            Language::Prose,
            Language::Other,
        ][..],
    )
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn a_reformat_is_credited_to_the_authors_of_the_lines_it_replaces(
        layout in relayout(),
        language in language(),
        overlapped in any::<bool>(),
    ) {
        let before: String = layout.before.iter().map(|(_, line)| line.as_str()).collect();
        let written: BTreeMap<String, Option<&str>> = layout
            .before
            .iter()
            .map(|(author, line)| (line_key(line.as_bytes()), *author))
            .collect();
        let change = Change {
            before: before.as_bytes(),
            after: layout.after.as_bytes(),
            language,
            command: ME,
            overlapped,
        };
        let credited = authors(&change, |key| match written.get(key) {
            Some(Some(session)) => Author::Session((*session).to_owned()),
            _ => Author::Committed,
        });
        let Some(credited) = credited else {
            return Err(TestCaseError::fail("two small versions could not be compared"));
        };
        let committed = written.values().any(Option::is_none);
        for (session, lines) in &credited.sessions {
            // A session is credited with removing only lines it wrote; the
            // command's session with only lines in `HEAD`, and only when no
            // other session's command overlapped it.
            let own = |key: &String| match written.get(key) {
                Some(Some(author)) => author == session,
                Some(None) => session == ME && !overlapped,
                None => false,
            };
            prop_assert!(
                lines.removed.iter().all(own),
                "{session} is credited with removing lines it didn't write: {credited:?}"
            );
            prop_assert!(session != ME || (committed && !overlapped), "{credited:?}");
        }
        // With no line of unknown owner, every line the rewrite gives is
        // someone's.
        if !(committed && overlapped) {
            let given: BTreeSet<&String> =
                credited.sessions.values().flat_map(|lines| &lines.added).collect();
            let old: BTreeSet<String> = written.keys().cloned().collect();
            for line in layout.after.split_inclusive('\n') {
                let key = line_key(line.as_bytes());
                prop_assert!(
                    old.contains(&key) || given.contains(&key),
                    "{line:?} is credited to no session: {credited:?}"
                );
            }
        }
    }

    #[test]
    fn re_indenting_a_python_statement_changes_its_tokens(
        indents in prop::collection::vec(0_usize..4, 1..8),
        line in any::<prop::sample::Index>(),
        by in 1_usize..3,
    ) {
        let text = |indents: &[usize]| -> String {
            indents
                .iter()
                .enumerate()
                .map(|(at, indent)| format!("{}{} = {at}\n", "    ".repeat(*indent), g::word(at)))
                .collect()
        };
        let mut moved = indents.clone();
        let at = line.index(moved.len());
        moved[at] += by;
        let (before, after) = (text(&indents), text(&moved));
        prop_assert_ne!(
            tokens(before.as_bytes(), Language::Python),
            tokens(after.as_bytes(), Language::Python)
        );
    }

    #[test]
    fn re_wrapping_a_python_call_inside_its_parentheses_keeps_its_tokens(
        arguments in 1_usize..6,
        indent in 0_usize..3,
        breaks in prop::collection::vec(any::<bool>(), 6),
    ) {
        let pad = "    ".repeat(indent);
        let names: Vec<String> = (0..arguments).map(g::word).collect();
        let flat = format!("{pad}call({})\n", names.join(", "));
        let mut wrapped = format!("{pad}call(");
        for (at, name) in names.iter().enumerate() {
            if breaks[at] {
                wrapped.push_str(&format!("\n{pad}        "));
            }
            wrapped.push_str(name);
            if at + 1 < names.len() {
                wrapped.push_str(", ");
            }
        }
        wrapped.push_str(")\n");
        prop_assert_eq!(
            tokens(flat.as_bytes(), Language::Python),
            tokens(wrapped.as_bytes(), Language::Python)
        );
    }
}
