use super::{Edit, Hunk, HunkLine};
use std::collections::BTreeSet;

const MAX_PATCH_BYTES: usize = 4 * 1024 * 1024;
const MAX_PATCH_PATHS: usize = 64;

#[derive(Clone, Copy)]
enum Section {
    Add,
    Delete,
    Update {
        moved: bool,
        body: bool,
        ended: bool,
    },
}

fn finish_section(section: Option<Section>) -> Result<(), &'static str> {
    if matches!(section, Some(Section::Update { body: false, .. })) {
        return Err("empty apply_patch update is unsupported");
    }
    Ok(())
}

fn insert_path(paths: &mut BTreeSet<String>, path: &str) -> Result<(), &'static str> {
    if path.trim().is_empty() || path.len() > 4096 || path.chars().any(char::is_control) {
        return Err("apply_patch path is empty, too long, or contains control characters");
    }
    paths.insert(path.to_owned());
    if paths.len() > MAX_PATCH_PATHS {
        return Err("apply_patch names more than 64 paths; no partial admission");
    }
    Ok(())
}

/// Extracts the complete resource set from the supported local patch grammar.
/// Unknown directives reject the whole patch; this parser does not read or apply files.
pub fn patch_paths(patch: &str) -> Result<Vec<String>, &'static str> {
    if patch.len() > MAX_PATCH_BYTES {
        return Err("apply_patch exceeds the 4 MiB supported patch limit");
    }
    let mut lines = patch.trim().lines().peekable();
    if lines.next().map(str::trim) != Some("*** Begin Patch") {
        return Err("apply_patch requires a literal Begin Patch envelope");
    }
    let mut section = None;
    let mut paths = BTreeSet::new();
    let mut ended = false;
    while let Some(line) = lines.next() {
        if lines.peek().is_none() && line.trim() == "*** End Patch" {
            finish_section(section)?;
            ended = true;
            break;
        }
        let header = [
            ("*** Add File: ", Section::Add),
            ("*** Delete File: ", Section::Delete),
            (
                "*** Update File: ",
                Section::Update {
                    moved: false,
                    body: false,
                    ended: false,
                },
            ),
        ]
        .into_iter()
        .find_map(|(prefix, next)| line.strip_prefix(prefix).map(|path| (path, next)));
        if let Some((path, next)) = header {
            finish_section(section)?;
            insert_path(&mut paths, path)?;
            section = Some(next);
            continue;
        }
        if let Some(path) = line.strip_prefix("*** Move to: ") {
            match section.as_mut() {
                Some(Section::Update {
                    moved,
                    body: false,
                    ended: false,
                }) if !*moved => {
                    insert_path(&mut paths, path)?;
                    *moved = true;
                    continue;
                }
                _ => return Err("apply_patch move must precede the update body"),
            }
        }
        if line == "*** End of File" {
            match section.as_mut() {
                Some(Section::Update {
                    body: true, ended, ..
                }) if !*ended => {
                    *ended = true;
                    continue;
                }
                _ => return Err("apply_patch End of File is outside an update body"),
            }
        }
        if line.is_empty() && section.is_some() {
            continue;
        }
        match section.as_mut() {
            Some(Section::Add) if line.starts_with('+') => {}
            Some(Section::Update {
                body, ended: false, ..
            }) => {
                if line == "@@" || line.starts_with("@@ ") {
                    continue;
                }
                if line.starts_with(['+', '-', ' ']) {
                    *body = true;
                } else {
                    return Err("unrecognized apply_patch update body; no partial admission");
                }
            }
            _ => return Err("unrecognized apply_patch directive; no partial admission"),
        }
    }
    if !ended || paths.is_empty() {
        return Err("apply_patch requires a complete, nonempty patch");
    }
    Ok(paths.into_iter().collect())
}

pub(crate) enum PatchSection {
    Update(Vec<Hunk>),
    Whole(String),
    Skip,
}

/// Parses each file section of a patch and returns only paths named in a single section.
pub(crate) fn unique_sections(patch: &str) -> Vec<(String, PatchSection)> {
    let mut sections: Vec<(String, PatchSection)> = Vec::new();
    for line in patch.trim().lines() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if let Some(path) = line.strip_prefix("*** Update File: ") {
            sections.push((path.to_owned(), PatchSection::Update(Vec::new())));
            continue;
        }
        if let Some(path) = line
            .strip_prefix("*** Add File: ")
            .or_else(|| line.strip_prefix("*** Delete File: "))
        {
            sections.push((path.to_owned(), PatchSection::Whole(String::new())));
            continue;
        }
        let Some((_, current)) = sections.last_mut() else {
            continue;
        };
        if line.starts_with("*** Move to: ") {
            if matches!(current, PatchSection::Update(_)) {
                *current = PatchSection::Skip;
            }
            continue;
        }
        if line.starts_with("*** ") {
            continue;
        }
        match current {
            PatchSection::Update(hunks) => {
                if line == "@@" || line.starts_with("@@ ") || hunks.is_empty() {
                    hunks.push(Hunk::default());
                    if line.starts_with("@@") {
                        continue;
                    }
                }
                let Some(hunk) = hunks.last_mut() else {
                    continue;
                };
                let (kind, text) = if let Some(text) = line.strip_prefix('+') {
                    (HunkLine::Added, text)
                } else if let Some(text) = line.strip_prefix('-') {
                    (HunkLine::Removed, text)
                } else if let Some(text) = line.strip_prefix(' ') {
                    (HunkLine::Context, text)
                } else {
                    (HunkLine::Context, line)
                };
                hunk.lines.push((kind, text.to_owned()));
            }
            PatchSection::Whole(content) => {
                if let Some(text) = line.strip_prefix('+') {
                    content.push_str(text);
                    content.push('\n');
                }
            }
            PatchSection::Skip => {}
        }
    }
    let counts: Vec<usize> = sections
        .iter()
        .map(|(path, _)| sections.iter().filter(|(other, _)| other == path).count())
        .collect();
    sections
        .into_iter()
        .zip(counts)
        .filter_map(|(entry, count)| (count == 1).then_some(entry))
        .collect()
}

/// Returns the hunks of each `Update File` section of an accepted patch.
/// Added, deleted, moved, or repeated files have no entry and are held whole.
pub fn patch_edits(patch: &str) -> Vec<(String, Edit)> {
    unique_sections(patch)
        .into_iter()
        .filter_map(|(path, section)| match section {
            PatchSection::Update(hunks) => Some((path, Edit::Hunks(hunks))),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn whole_files(patch: &str) -> Vec<(String, String)> {
        unique_sections(patch)
            .into_iter()
            .filter_map(|(path, section)| match section {
                PatchSection::Whole(content) => Some((path, content)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn malformed_suffix_refuses_the_entire_patch_with_the_specific_reason() {
        for (suffix, reason) in [
            (
                "*** Update File: empty",
                "empty apply_patch update is unsupported",
            ),
            (
                "*** Move to: new",
                "apply_patch move must precede the update body",
            ),
            (
                "*** End of File",
                "apply_patch End of File is outside an update body",
            ),
            (
                "+body",
                "unrecognized apply_patch directive; no partial admission",
            ),
        ] {
            let patch = format!("*** Begin Patch\n*** Delete File: old\n{suffix}\n*** End Patch");
            assert_eq!(patch_paths(&patch), Err(reason), "{suffix}");
        }
    }

    #[test]
    fn patch_scope_includes_creations_deletions_and_both_sides_of_moves() {
        let patch = "*** Begin Patch\n*** Add File: new file.txt\n+created\n*** Delete File: old.txt\n*** Update File: before.rs\n*** Move to: after.rs\n@@\n-before\n+after\n*** End Patch";
        assert_eq!(
            patch_paths(patch).unwrap(),
            ["after.rs", "before.rs", "new file.txt", "old.txt"]
        );
    }

    /// Review comment 4722261554: a deleted file leaves nothing, so the
    /// rename hold sees every name it defined removed.
    #[test]
    fn whole_files_are_added_lines_or_empty_for_a_deletion_and_others_have_none() {
        let patch = "*** Begin Patch\n*** Add File: new.rs\n+pub fn n() {}\n+\n*** Delete File: gone.rs\n*** Update File: a.rs\n@@\n-x\n+y\n*** Update File: m.rs\n*** Move to: n.rs\n@@\n-o\n+p\n*** Delete File: twice.rs\n*** Add File: twice.rs\n+t\n*** End Patch";
        assert!(patch_paths(patch).is_ok());
        assert_eq!(
            whole_files(patch),
            [
                ("new.rs".to_owned(), "pub fn n() {}\n\n".to_owned()),
                ("gone.rs".to_owned(), String::new()),
            ]
        );
        let crlf = "*** Begin Patch\r\n*** Delete File: gone.rs\r\n*** End Patch\r\n";
        assert_eq!(whole_files(crlf), [("gone.rs".to_owned(), String::new())]);
    }

    #[test]
    fn update_sections_yield_hunks_and_other_sections_are_held_whole() {
        use HunkLine::*;
        let patch = "*** Begin Patch\n*** Update File: a.rs\n@@ fn a()\n x\n-y\n+z\n@@\n-p\n+q\n*** Add File: new.rs\n+n\n*** Update File: m.rs\n*** Move to: n.rs\n@@\n-o\n+p\n*** Delete File: d.rs\n*** Update File: twice.rs\n@@\n-a\n+b\n*** Update File: twice.rs\n@@\n-c\n+d\n*** End Patch";
        assert!(patch_paths(patch).is_ok());
        let hunk = |lines: &[(HunkLine, &str)]| Hunk {
            lines: lines
                .iter()
                .map(|(kind, text)| (*kind, (*text).into()))
                .collect(),
        };
        assert_eq!(
            patch_edits(patch),
            [(
                "a.rs".to_owned(),
                Edit::Hunks(vec![
                    hunk(&[(Context, "x"), (Removed, "y"), (Added, "z")]),
                    hunk(&[(Removed, "p"), (Added, "q")]),
                ])
            )]
        );
        // A first hunk without a header, an empty context line, CRLF.
        let bare = "*** Begin Patch\r\n*** Update File: b.rs\r\n-old\r\n\r\n+new\r\n*** End of File\r\n*** End Patch\r\n";
        assert_eq!(
            patch_edits(bare),
            [(
                "b.rs".to_owned(),
                Edit::Hunks(vec![hunk(&[
                    (Removed, "old"),
                    (Context, ""),
                    (Added, "new")
                ])])
            )]
        );
    }

    #[test]
    fn body_lines_that_look_like_headers_never_expand_scope() {
        for prefix in [" ", "+", "-"] {
            for marker in [
                "*** Add File: hidden.txt",
                "*** Delete File: hidden.txt",
                "*** Move to: hidden.txt",
                "*** End Patch",
            ] {
                let patch = format!(
                    "*** Begin Patch\n*** Update File: actual.txt\n@@\n{prefix}{marker}\n*** End Patch"
                );
                assert_eq!(patch_paths(&patch).unwrap(), ["actual.txt"], "{patch}");
            }
        }
    }

    #[test]
    fn unfamiliar_or_ambiguous_patch_shapes_are_unsupported_as_a_whole() {
        for patch in [
            "*** Begin Patch\n*** End Patch",
            "*** Begin Patch\n*** Update File: a.txt\n*** End Patch",
            "*** Begin Patch\n*** Delete File: \n*** End Patch",
            "*** Begin Patch\n*** Environment ID: remote\n*** Delete File: a.txt\n*** End Patch",
            "*** Begin Patch\n*** Workdir: elsewhere\n*** Delete File: a.txt\n*** End Patch",
            "*** Begin Patch\n*** Add File: a.txt\n*** Move to: b.txt\n*** End Patch",
            "*** Begin Patch\n*** Update File: a.txt\n+x\n*** Move to: b.txt\n*** End Patch",
            "*** Begin Patch\n*** Delete File: a.txt\nunparsed\n*** End Patch",
            "*** Begin Patch\n*** Add File: a.txt\n+x\n*** Rename File: b.txt\n*** End Patch",
            "*** Begin Patch\n*** Delete File: a.txt\n*** End Patch\ntrailer",
            "<<EOF\n*** Begin Patch\n*** Delete File: a.txt\n*** End Patch\nEOF",
        ] {
            assert!(patch_paths(patch).is_err(), "{patch}");
        }
    }

    #[test]
    fn scope_is_deduplicated_bounded_and_independent_of_file_order() {
        let mut patch = String::from("*** Begin Patch\n");
        for i in (0..64).rev() {
            patch.push_str(&format!("*** Delete File: f{i:02}.txt\n"));
        }
        patch.push_str("*** Delete File: f00.txt\n*** End Patch");
        let paths = patch_paths(&patch).unwrap();
        assert_eq!(paths.len(), 64);
        assert_eq!(paths.first().unwrap(), "f00.txt");
        assert_eq!(paths.last().unwrap(), "f63.txt");
        let oversized = patch.replace("*** End Patch", "*** Delete File: extra.txt\n*** End Patch");
        assert!(patch_paths(&oversized).is_err());
    }

    #[test]
    fn unicode_and_crlf_preserve_the_exact_named_resources() {
        let patch = "*** Begin Patch\r\n*** Update File: src/日本語.rs\r\n@@ fn sample()\r\n-old\r\n+new\r\n*** End of File\r\n*** End Patch\r\n";
        assert_eq!(patch_paths(patch).unwrap(), ["src/日本語.rs"]);
    }
}
