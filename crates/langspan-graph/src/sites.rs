//! Where a name is written as code in one file, to the byte, for a typed
//! rename (roadmap B20, issue #36).
//!
//! A site is an identifier node whose text is the name: a definition's own
//! name or a reference, of the kinds `extract` counts as references. Text
//! in a comment or a string is never a site. Like every answer of this
//! crate, it is a name match: nothing resolves scopes.

use crate::{Language, MAX_SOURCE_BYTES, is_reference, line, text};

/// Sites returned for one file at most; past it the answer is partial.
pub const MAX_SITES: usize = 20_000;

/// One identifier written as the name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Site {
    pub bytes: std::ops::Range<usize>,
    /// One-based.
    pub line: u32,
    /// Written after `.` or `->`, as a member of something else.
    pub member: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NameSites {
    /// In order of position.
    pub sites: Vec<Site>,
    /// The parser reported a syntax error, or `MAX_SITES` was reached: a
    /// site may be missing or misplaced.
    pub partial: bool,
}

/// Every site of `name` in `source`. `None` when nothing can be said: the
/// input is over `MAX_SOURCE_BYTES` or the parser cannot be prepared.
pub fn name_sites(language: Language, source: &[u8], name: &str) -> Option<NameSites> {
    if source.len() > MAX_SOURCE_BYTES || name.is_empty() {
        return None;
    }
    let tree = crate::calls::parse(language, source).ok()?;
    let mut found = NameSites {
        partial: tree.root_node().has_error(),
        ..NameSites::default()
    };
    // An explicit stack: nesting depth is attacker-controlled.
    let mut stack = vec![tree.root_node()];
    while let Some(node) = stack.pop() {
        if node.child_count() == 0
            && is_reference(language, node.kind())
            && text(node, source) == name
        {
            if found.sites.len() == MAX_SITES {
                found.partial = true;
                break;
            }
            let before = source.get(..node.start_byte()).unwrap_or_default();
            let before = before.trim_ascii_end();
            found.sites.push(Site {
                bytes: node.byte_range(),
                line: line(node),
                member: before.ends_with(b".") || before.ends_with(b"->"),
            });
        }
        let mut cursor = node.walk();
        let children: Vec<_> = node.children(&mut cursor).collect();
        stack.extend(children.into_iter().rev());
    }
    Some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(language: Language, source: &str, name: &str) -> Vec<(u32, bool)> {
        name_sites(language, source.as_bytes(), name)
            .unwrap()
            .sites
            .iter()
            .map(|site| (site.line, site.member))
            .collect()
    }

    #[test]
    fn a_definition_and_its_calls_are_sites_and_a_comment_or_string_is_not() {
        let source = "// upload here\npub fn upload() {}\nfn main() {\n    upload();\n    let s = \"upload\";\n    net::upload();\n    x.upload();\n}\n";
        assert_eq!(
            lines(Language::Rust, source, "upload"),
            [(2, false), (4, false), (6, false), (7, true)]
        );
        let found = name_sites(Language::Rust, source.as_bytes(), "upload").unwrap();
        assert!(!found.partial);
        for site in &found.sites {
            assert_eq!(&source[site.bytes.clone()], "upload");
        }
    }

    #[test]
    fn a_longer_name_and_each_language_s_member_access_are_told_apart() {
        assert_eq!(
            lines(
                Language::Python,
                "def upload():\n    pass\n# upload\nupload_all()\nself.upload()\n",
                "upload"
            ),
            [(1, false), (5, true)]
        );
        assert_eq!(
            lines(
                Language::C,
                "void upload(void);\nvoid f(struct s *p) { p->upload(); upload(); }\n",
                "upload"
            ),
            [(1, false), (2, true), (2, false)]
        );
    }

    #[test]
    fn a_syntax_error_makes_the_answer_partial_and_too_large_a_file_has_none() {
        assert!(
            name_sites(Language::Rust, b"fn upload( {", "upload")
                .unwrap()
                .partial
        );
        let large = vec![b' '; MAX_SOURCE_BYTES + 1];
        assert_eq!(name_sites(Language::Rust, &large, "upload"), None);
    }
}
