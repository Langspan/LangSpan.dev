//! `add_parameter` planned from text alone, like the rename: a new last
//! parameter in the one definition, and a default argument passed last in
//! every call. No I/O, so every rule here is tested in-process.

use super::plan::{
    MAX_FILES, Parameter, Plan, Why, apply_edits, behind, blocking_refusal, collect_files,
    index_refusal, mention, not_code_mentions, parsed_sites, word_mentions,
};
use langspan_core::{GraphCoverage, SymbolRef};
use langspan_graph::{List, Role};
use std::borrow::Cow;

/// A parameter to add: the function's name, the parameter as it is
/// written in the definition, and the argument every call passes for it.
pub struct Addition<'a> {
    pub symbol: &'a str,
    pub parameter: &'a str,
    pub default: &'a str,
}

/// The addition across `files` (path, content or `None` when it could not
/// be read), given the index's definitions of the name and its coverage.
/// `truncated`: more files mention the name than were given.
pub(super) fn plan(
    addition: &Addition,
    definitions: &[SymbolRef],
    coverage: &GraphCoverage,
    files: &[(String, Option<String>)],
    truncated: bool,
) -> Plan {
    let from = addition.symbol;
    let mut plan = Plan::new(from, from, definitions);
    plan.parameter = Some(Parameter {
        text: addition.parameter.into(),
        default: addition.default.into(),
    });
    let method = definitions.iter().all(|symbol| symbol.kind == "method");
    let def_place = plan.definition.clone();
    let mut defined_here = false;
    collect_files(&mut plan, files, from, |path, text, language| {
        let Some(sites) = parsed_sites(language, text, from) else {
            return (None, word_mentions(path, text, from, Why::Unparsed));
        };
        let (mut mentions, mut inserts) = (Vec::new(), Vec::new());
        for site in &sites {
            let item = |list: List, item: &str| {
                let comma = if list.after_item { ", " } else { "" };
                (
                    list.at..list.at,
                    Cow::Owned(format!("{comma}{item}")),
                    site.line,
                )
            };
            match site.role {
                _ if site.member && !method => mentions.push(mention(path, site.line, Why::Member)),
                Role::Import => {}
                Role::Definition(Some(list)) => {
                    inserts.push(item(list, addition.parameter));
                    defined_here |= def_place
                        .as_ref()
                        .is_some_and(|p| p.path == path && p.line == site.line);
                }
                Role::Call(Some(list)) => inserts.push(item(list, addition.default)),
                Role::Definition(None) | Role::Call(None) => {
                    mentions.push(mention(path, site.line, Why::NoRoom));
                }
                Role::Value => mentions.push(mention(path, site.line, Why::NotCalled)),
            }
        }
        not_code_mentions(path, text, from, &sites, &mut mentions);
        (apply_edits(path, text, inserts).flatten(), mentions)
    });
    plan.refused = index_refusal(from, definitions, coverage)
        .or_else(|| truncated.then(|| format!("more than {MAX_FILES} files mention {from}")))
        .or_else(|| blocking_refusal(from, &plan.unresolved))
        .or_else(|| (!defined_here).then(|| behind(from, definitions)));
    plan
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::refactor::plan::{
        tests::{complete, symbol},
        unified_diff,
    };

    const ADD: Addition = Addition {
        symbol: "upload",
        parameter: "retries: u32",
        default: "3",
    };

    fn files(extra: &[(&str, &str)]) -> Vec<(String, Option<String>)> {
        [
            ("src/cli.rs", "use crate::net::upload;\nfn main() {\n    // upload it\n    upload(\"a\");\n    net::upload(\n        \"b\",\n    );\n    upload(upload_all());\n}\n"),
            ("src/net.rs", "pub fn upload(path: &str) {}\n"),
            ("docs/usage.md", "Run upload to send a file.\n"),
        ]
        .iter()
        .chain(extra)
        .map(|(path, text)| ((*path).to_owned(), Some((*text).to_owned())))
        .collect()
    }

    #[test]
    fn the_definition_takes_the_parameter_and_every_call_the_default() {
        let defined = [symbol("src/net.rs", 1, "function")];
        let plan = plan(&ADD, &defined, &complete(), &files(&[]), false);
        assert_eq!(plan.refused, None);
        assert_eq!(
            unified_diff(&plan.files),
            "--- a/src/cli.rs\n+++ b/src/cli.rs\n@@ -4,1 +4,1 @@\n-    upload(\"a\");\n+    upload(\"a\", 3);\n\
             @@ -6,1 +6,1 @@\n-        \"b\",\n+        \"b\", 3,\n@@ -8,1 +8,1 @@\n-    upload(upload_all());\n+    upload(upload_all(), 3);\n\
             --- a/src/net.rs\n+++ b/src/net.rs\n@@ -1,1 +1,1 @@\n-pub fn upload(path: &str) {}\n+pub fn upload(path: &str, retries: u32) {}\n"
        );
        assert_eq!(plan.files[0].lines, [4, 5, 8]);
        let left: Vec<(&str, u32, Why)> = plan
            .unresolved
            .iter()
            .map(|m| (m.path.as_str(), m.line, m.why))
            .collect();
        assert_eq!(
            left,
            [
                ("src/cli.rs", 3, Why::NotCode),
                ("docs/usage.md", 1, Why::NotIndexed)
            ]
        );
    }

    #[test]
    fn a_use_as_a_value_a_list_without_room_and_the_index_s_doubts_refuse_the_apply() {
        let one = [symbol("src/net.rs", 1, "function")];
        let refused = |defined: &[SymbolRef], coverage, extra: &[(&str, &str)], truncated| {
            plan(&ADD, defined, &coverage, &files(extra), truncated)
                .refused
                .unwrap_or_default()
        };
        let value = [("src/x.rs", "fn f() { run(upload); }\n")];
        assert!(
            refused(&one, complete(), &value, false)
                .starts_with("src/x.rs:1 mentions upload used as a value")
        );
        let python = [("app.py", "upload(*paths)\n")];
        assert!(
            refused(&one, complete(), &python, false)
                .contains("app.py:1 mentions upload where its list ends")
        );
        let member = [("src/x.rs", "fn f() { a.upload(1); }\n")];
        assert!(refused(&one, complete(), &member, false).contains("as a member"));
        let broken = [("src/y.rs", "fn f( { upload(); \n")];
        assert!(refused(&one, complete(), &broken, false).contains("did not parse"));
        let two = [
            symbol("src/net.rs", 1, "function"),
            symbol("src/b.rs", 2, "function"),
        ];
        assert!(refused(&two, complete(), &[], false).contains("2 definitions"));
        assert!(refused(&[], complete(), &[], false).contains("no definition"));
        let blind = GraphCoverage {
            blind_in_scope: 1,
            ..complete()
        };
        assert!(refused(&one, blind, &[], false).contains("incomplete"));
        assert!(
            refused(&one, complete(), &[], true).contains("more than 256 files mention upload")
        );
        let moved = [symbol("src/net.rs", 9, "function")];
        assert!(refused(&moved, complete(), &[], false).contains("index is behind"));
        // A method's member calls are calls.
        let method = [symbol("src/net.rs", 1, "method")];
        assert_eq!(refused(&method, complete(), &member, false), "");
    }
}
