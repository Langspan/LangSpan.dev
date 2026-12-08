//! The LangSpan block for `AGENTS.md` and rules files
//! (roadmap I7, [ADR 0018](../../docs/adr/0018-other-hosts-after-launch.md)).
//!
//! `langspan guidance` prints it; `guidance install` inserts it between two
//! marker lines, and `guidance remove` takes exactly those lines out again,
//! preserving every other byte of the owner's file.

use crate::install;
use std::{
    fs,
    path::{Component, Path, PathBuf},
};

const BODY: &str = include_str!("guidance.md");
const BEGIN: &str = "<!-- langspan:begin -->";
const END: &str = "<!-- langspan:end -->";
#[cfg(test)]
const MAX_BYTES: usize = 1500;
const CURSOR_RULE: &str = "---\ndescription: \"LangSpan coordinates the agent sessions working in this repository.\"\nalwaysApply: true\n---\n";

/// The forms `langspan guidance --format` prints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Format {
    Agents,
    CursorRules,
}

impl Format {
    pub(crate) const USAGE: &str = "agents|cursor-rules";

    pub(crate) fn from_name(name: &str) -> Option<Self> {
        match name {
            "agents" => Some(Self::Agents),
            "cursor-rules" => Some(Self::CursorRules),
            _ => None,
        }
    }
}

fn block() -> String {
    format!("{BEGIN}\n{BODY}{END}\n")
}

/// The text `langspan guidance --format` prints.
pub(crate) fn render(format: Format) -> String {
    match format {
        Format::Agents => block(),
        Format::CursorRules => format!("{CURSOR_RULE}{}", block()),
    }
}

/// The MCP tools the block names: every `langspan_*` span between backticks.
pub fn tools() -> Vec<&'static str> {
    BODY.split('`')
        .skip(1)
        .step_by(2)
        .filter(|span| span.starts_with("langspan_"))
        .collect()
}

/// Locate LangSpan's block by inclusive line index, refusing malformed,
/// duplicate, or hand-edited blocks.
fn find(lines: &[&str]) -> Result<Option<(usize, usize)>, String> {
    let (mut open, mut found) = (None, None);
    for (index, line) in lines.iter().enumerate() {
        let number = index + 1;
        let trimmed = line.trim();
        if trimmed == BEGIN {
            if let Some(start) = open {
                return Err(format!(
                    "line {number} begins a LangSpan block inside the one begun at line {}",
                    start + 1
                ));
            }
            if let Some((start, _)) = found {
                return Err(format!(
                    "a second LangSpan block begins at line {number}; the first begins at line {}. Delete one by hand",
                    start + 1
                ));
            }
            open = Some(index);
        } else if trimmed == END {
            let Some(start) = open.take() else {
                return Err(format!(
                    "line {number} ends a LangSpan block that no line begins"
                ));
            };
            found = Some((start, index));
        } else if trimmed.starts_with("<!--")
            && (trimmed.contains("langspan:begin") || trimmed.contains("langspan:end"))
        {
            return Err(format!(
                "line {number} is a changed LangSpan marker; LangSpan writes exactly {BEGIN} and {END}"
            ));
        }
    }
    if let Some(start) = open {
        return Err(format!(
            "line {} begins a LangSpan block that no line ends",
            start + 1
        ));
    }
    if let Some((start, end)) = found {
        let text = lines
            .get(start..=end)
            .unwrap_or(&[])
            .concat()
            .replace("\r\n", "\n");
        if text != block() {
            return Err(format!(
                "lines {}-{} hold a LangSpan block whose text LangSpan did not write (edited by hand, or from another version). Replace those lines with what `langspan guidance` prints, or delete them, and run this again",
                start + 1,
                end + 1
            ));
        }
    }
    Ok(found)
}

/// Number of leading lines belonging to YAML front matter (`---` ... `---`).
fn front_matter(lines: &[&str]) -> Result<usize, String> {
    let fence = |line: &&str| line.trim_end_matches(['\n', '\r']) == "---";
    if !lines.first().is_some_and(fence) {
        return Ok(0);
    }
    match lines.iter().enumerate().skip(1).find(|(_, l)| fence(l)) {
        None => Ok(0),
        Some((index, line)) if !line.ends_with('\n') => Err(format!(
            "the front matter's closing line {} has no newline after it; add one so the block can follow the front matter",
            index + 1
        )),
        Some((index, _)) => Ok(index + 1),
    }
}

/// Content with the block installed or removed; `Ok(None)` deletes the file.
fn plan(existing: Option<&str>, install: bool) -> Result<Option<String>, String> {
    let text = existing.unwrap_or("");
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let found = find(&lines).map_err(|e| format!("{e}; nothing was changed"))?;
    let planned = match (found, install) {
        (Some(_), true) | (None, false) => return Ok(existing.map(str::to_owned)),
        (None, true) if text.is_empty() => block(),
        (None, true) => {
            let top = front_matter(&lines).map_err(|e| format!("{e}; nothing was changed"))?;
            let (front, rest) = lines.split_at(top);
            format!("{}{}\n{}", front.concat(), block(), rest.concat())
        }
        (Some((start, end)), false) => {
            let mut after = end + 1;
            let head = lines.get(..start).unwrap_or(&[]);
            if start == front_matter(head).unwrap_or(0)
                && matches!(lines.get(after), Some(&"\n" | &"\r\n"))
            {
                after += 1;
            }
            format!(
                "{}{}",
                head.concat(),
                lines.get(after..).unwrap_or(&[]).concat()
            )
        }
    };
    Ok((!planned.is_empty()).then_some(planned))
}

/// Lines that differ between `old` and `new`, as `- ` and `+ ` lines.
fn diff(old: &str, new: &str) -> String {
    let old: Vec<&str> = old.split_inclusive('\n').collect();
    let new: Vec<&str> = new.split_inclusive('\n').collect();
    let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let (old_rest, new_rest) = (
        old.get(prefix..).unwrap_or(&[]),
        new.get(prefix..).unwrap_or(&[]),
    );
    let suffix = old_rest
        .iter()
        .rev()
        .zip(new_rest.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let mut out = String::new();
    for (sign, slice) in [
        ('-', old_rest.get(..old_rest.len() - suffix).unwrap_or(&[])),
        ('+', new_rest.get(..new_rest.len() - suffix).unwrap_or(&[])),
    ] {
        for text in slice {
            let text = text.trim_end_matches(['\n', '\r']);
            out.push(sign);
            if !text.is_empty() {
                out.push(' ');
                out.push_str(text);
            }
            out.push('\n');
        }
    }
    out
}

/// Resolve relative `file` under `root`, requiring its parent to exist inside
/// canonicalized `root`.
pub(crate) fn target(root: &Path, file: &str) -> Result<PathBuf, crate::Error> {
    let relative = Path::new(file);
    if file.is_empty()
        || !relative
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
    {
        return Err(format!(
            "--file {file:?} must be a path inside --root, such as AGENTS.md, without `..`; nothing was changed"
        )
        .into());
    }
    let root = fs::canonicalize(root)
        .map_err(|e| format!("--root {}: {e}; nothing was changed", root.display()))?;
    if !root.is_dir() {
        return Err(format!(
            "--root {} is not a directory; nothing was changed",
            root.display()
        )
        .into());
    }
    let path = root.join(relative);
    let parent = path.parent().unwrap_or(&root);
    let folder = fs::canonicalize(parent).map_err(|e| {
        format!(
            "{}: {e}; create the folder first. Nothing was changed",
            parent.display()
        )
    })?;
    if !folder.starts_with(&root) {
        return Err(format!(
            "{} leads outside --root {} through a symlink; nothing was changed",
            path.display(),
            root.display()
        )
        .into());
    }
    Ok(path)
}

/// One file's planned change, made from the bytes it held when planned.
pub(crate) struct FilePlan {
    path: PathBuf,
    install: bool,
    original: Option<Vec<u8>>,
    pub(crate) planned: Option<String>,
}

impl FilePlan {
    pub(crate) fn unchanged(&self) -> bool {
        self.original.as_deref() == self.planned.as_deref().map(str::as_bytes)
    }

    pub(crate) fn diff(&self) -> String {
        let old = self
            .original
            .as_deref()
            .map(String::from_utf8_lossy)
            .unwrap_or_default();
        diff(&old, self.planned.as_deref().unwrap_or(""))
    }

    /// Write or remove the file, unless it changed since it was planned.
    pub(crate) fn apply(&self) -> Result<(), crate::Error> {
        let path = &self.path;
        if self.planned.is_some() {
            let install = self.install;
            return install::write_planned(path, self.original.as_deref(), &|now| {
                let existing = install::parse_text(path, now)?;
                match plan(existing.as_deref(), install)
                    .map_err(|e| format!("{}: {e}", path.display()))?
                {
                    Some(text) => Ok(text.into_bytes()),
                    None => Err(format!(
                        "{} changed while LangSpan was writing it; nothing was written. Run this again",
                        path.display()
                    )
                    .into()),
                }
            })
            .map(|_| ());
        }
        if self.original.is_none() {
            return Ok(());
        }
        if crate::fs::settings_file::read_bytes(path)? != self.original {
            return Err(format!(
                "{} changed while LangSpan was removing its block; nothing was removed. Run this again",
                path.display()
            )
            .into());
        }
        fs::remove_file(path).map_err(|e| format!("remove {}: {e}", path.display()).into())
    }
}

/// Plan the block's change to `path`, refusing symlinks, oversized/non-UTF-8
/// files, broken/edited markers, and missing files without `create`.
pub(crate) fn plan_file(
    path: &Path,
    install: bool,
    create: bool,
) -> Result<FilePlan, crate::Error> {
    if fs::symlink_metadata(path).is_ok_and(|m| !m.is_file()) {
        return Err(format!(
            "{} is a symlink or not a regular file; LangSpan never writes through one. Nothing was changed",
            path.display()
        )
        .into());
    }
    let original = crate::fs::settings_file::read_bytes(path)?;
    if install && original.is_none() && !create {
        return Err(format!(
            "{} does not exist; add --create to create it with only LangSpan's block. Nothing was changed",
            path.display()
        )
        .into());
    }
    let existing = install::parse_text(path, original.as_deref())?;
    let planned =
        plan(existing.as_deref(), install).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(FilePlan {
        path: path.to_owned(),
        install,
        original,
        planned,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWNER: &str = "# Notes\n\nUse tabs.";

    #[test]
    fn the_block_stays_small_and_names_its_markers_once() {
        let text = block();
        assert!(text.len() <= MAX_BYTES, "{} bytes", text.len());
        assert_eq!(text.matches(BEGIN).count(), 1);
        assert_eq!(text.matches(END).count(), 1);
        assert!(!BODY.contains("langspan:"));
        for format in [Format::Agents, Format::CursorRules] {
            assert!(render(format).len() <= MAX_BYTES);
        }
    }

    #[test]
    fn the_block_names_only_tools_the_server_lists() {
        let named = tools();
        for tool in [
            "langspan_brief",
            "langspan_intent_set",
            "langspan_admit",
            "langspan_complete",
            "langspan_commit_mine",
        ] {
            assert!(named.contains(&tool), "{tool} missing");
        }
        for tool in named {
            assert!(
                crate::hosts::tool_names::TOOL_NAMES.contains(&tool),
                "{tool} is not a LangSpan tool"
            );
        }
    }

    #[test]
    fn install_then_remove_gives_back_every_byte() {
        for original in [OWNER, "", "\n", "x\n", "\r\nA\r\n", "\n\nB"] {
            let installed = plan(Some(original), true).unwrap().unwrap();
            assert!(installed.starts_with(&block()));
            assert_eq!(plan(Some(&installed), true).unwrap().unwrap(), installed);
            let removed = plan(Some(&installed), false).unwrap();
            assert_eq!(removed.as_deref().unwrap_or(""), original, "{original:?}");
        }
        assert_eq!(plan(None, true).unwrap().unwrap(), block());
        assert_eq!(plan(None, false).unwrap(), None);
        assert_eq!(plan(Some(&block()), false).unwrap(), None);
    }

    #[test]
    fn a_block_in_crlf_is_still_langspans() {
        let crlf = format!("{}\r\n{OWNER}", block().replace('\n', "\r\n"));
        assert_eq!(plan(Some(&crlf), true).unwrap().unwrap(), crlf);
        assert_eq!(plan(Some(&crlf), false).unwrap().unwrap(), OWNER);
    }

    #[test]
    fn the_diff_shows_only_the_changed_lines() {
        let installed = plan(Some(OWNER), true).unwrap().unwrap();
        let shown = diff(OWNER, &installed);
        assert!(shown.starts_with(&format!("+ {BEGIN}\n")), "{shown}");
        assert!(shown.ends_with(&format!("+ {END}\n+\n")), "{shown}");
        assert_eq!(shown.lines().count(), block().lines().count() + 1);
        let back = diff(&installed, OWNER);
        assert!(back.lines().all(|line| line.starts_with('-')), "{back}");
        assert_eq!(diff(OWNER, OWNER), "");
    }
}
