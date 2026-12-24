//! Prompt analysis: what a hook takes from the owner's prompt (its summary,
//! line digests, candidate identifiers and qualifiers). Pure text handling.
use crate::ids::sha256;
use crate::text::redact::redact;
use crate::text::{SUMMARY_LIMIT, clean};

/// The marker of a prompt's own task line, compared without regard to case.
const TASK_MARKER: &str = "task:";

/// Only this much of a prompt is searched for identifiers and qualifiers.
pub(crate) const PROMPT_SCAN_BYTES: usize = 16 * 1024;

/// Returns the owner's prompt in one line: its `Task:` line if present among the
/// leading `MAX_PROMPT_LINES` non-empty lines, otherwise its first non-empty line.
/// Redacts secrets before capping at `SUMMARY_LIMIT` bytes; returns `None` for slash commands
/// and for the notification a host submits when a background task ends.
pub fn prompt_summary(prompt: &str) -> Option<String> {
    PromptLines::new(prompt).summary()
}

/// Returns digests of the summaries of `prompt`'s leading non-empty lines, at most
/// `MAX_PROMPT_LINES`, or empty for a slash command.
pub fn prompt_line_digests(prompt: &str) -> Vec<String> {
    PromptLines::new(prompt).digests()
}

/// Returns the summary of `prompt`'s non-empty line at `index`, counting from zero.
pub fn prompt_line(prompt: &str, index: usize) -> Option<String> {
    PromptLines::new(prompt).0.into_iter().nth(index)
}

/// Redacted, whitespace-collapsed, capped summaries of a prompt's leading non-empty lines.
/// Empty when the prompt starts with a slash command or a background task's notification.
pub(crate) struct PromptLines(pub(crate) Vec<String>);

impl PromptLines {
    pub(crate) fn new(prompt: &str) -> Self {
        let mut scanned = 0;
        let lines: Vec<String> = prompt
            .lines()
            .take_while(|line| {
                let first = scanned == 0;
                scanned += line.len() + 1;
                first || scanned <= PROMPT_SCAN_BYTES
            })
            .filter(|line| !line.trim().is_empty())
            .take(langspan_core::MAX_PROMPT_LINES)
            .map(|line| {
                clean(
                    &redact(line)
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" "),
                    SUMMARY_LIMIT,
                )
            })
            .filter(|line| !line.is_empty())
            .collect();
        let names_no_task = lines.first().is_some_and(|line| {
            line.starts_with("<task-notification>")
                || line
                    .split(' ')
                    .next()
                    .is_some_and(|word| word.starts_with('/') && word.matches('/').count() == 1)
        });
        Self(if names_no_task { Vec::new() } else { lines })
    }

    /// Returns the text of the first line marked `Task:`, without the marker.
    pub(crate) fn task_line(&self) -> Option<String> {
        self.0.iter().find_map(|line| {
            let (head, tail) = line.split_at_checked(TASK_MARKER.len())?;
            let task = tail.trim_start();
            (head.eq_ignore_ascii_case(TASK_MARKER) && !task.is_empty()).then(|| task.to_owned())
        })
    }

    pub(crate) fn summary(&self) -> Option<String> {
        self.task_line().or_else(|| self.0.first().cloned())
    }

    pub(crate) fn digests(&self) -> Vec<String> {
        self.0
            .iter()
            .map(|line| {
                let mut hex = sha256::hex(&sha256::digest(line.as_bytes()));
                hex.truncate(32);
                hex
            })
            .collect()
    }
}

fn scan_prefix(prompt: &str) -> &str {
    let end = prompt.floor_char_boundary(PROMPT_SCAN_BYTES);
    prompt.get(..end).unwrap_or(prompt)
}

/// Words that match the identifier grammar but are almost always prose or keywords.
const STOP_WORDS: &str = "\
    about add after again all also and any are been before both bug but call can change check \
    class code const continue could create def delete did does done each else error false file \
    files first fix for from func function had has have here how impl implement into its just \
    last let like line look make may method more move must mut need new next none not now null \
    only other our out please pub refactor remove rename return run same see self should some \
    struct test tests than that the their them then there these they this those true type update \
    use using very want was way were what when where which while who why will with work would \
    write yes you your";

/// Returns candidate identifiers in a prompt for a source-index lookup: ASCII words
/// in the index's name grammar, common words skipped, distinct, at most `CONTEXT_NAMES`.
/// Code-shaped words come first, then plain words, each in prompt order.
pub fn prompt_identifiers(prompt: &str) -> Vec<String> {
    let word_char = |c: char| c.is_alphanumeric() || c == '_';
    let (mut code, mut plain) = (Vec::new(), Vec::new());
    let mut rest = scan_prefix(prompt);
    while code.len() < langspan_core::CONTEXT_NAMES {
        let Some(start) = rest.find(word_char) else {
            break;
        };
        let Some((prefix, tail)) = rest.split_at_checked(start) else {
            break;
        };
        let len = tail.find(|c| !word_char(c)).unwrap_or(tail.len());
        let Some((word, after)) = tail.split_at_checked(len) else {
            break;
        };
        rest = after;
        if !langspan_core::is_graph_name(word)
            || STOP_WORDS
                .split_ascii_whitespace()
                .any(|stop| stop.eq_ignore_ascii_case(word))
        {
            continue;
        }
        let shaped = word.bytes().any(|b| b == b'_' || b.is_ascii_digit())
            || word.chars().skip(1).any(|c| c.is_ascii_uppercase());
        let joined = matches!(prefix.chars().next_back(), Some('`' | '.' | ':'))
            || after.starts_with(['`', '('])
            || after
                .strip_prefix('.')
                .is_some_and(|s| s.starts_with(word_char))
            || after
                .strip_prefix("::")
                .is_some_and(|s| s.starts_with(word_char));
        if code.iter().chain(&plain).any(|seen| seen == word) {
            continue;
        }
        if shaped || joined {
            code.push(word.to_owned());
        } else if plain.len() < langspan_core::CONTEXT_NAMES {
            plain.push(word.to_owned());
        }
    }
    code.extend(plain);
    code.truncate(langspan_core::CONTEXT_NAMES);
    code
}

/// Source file extensions a prompt's file name may end with.
const SOURCE_EXTENSIONS: &[&str] = &[
    "rs", "py", "ts", "tsx", "js", "jsx", "mjs", "cjs", "go", "java",
];

/// Returns paths and qualifiers the prompt names to rank definitions (roadmap C2):
/// relative paths, source file names, and leading parts of qualified names.
pub fn prompt_qualifiers(prompt: &str) -> Vec<String> {
    let part = |c: char| c.is_ascii_alphanumeric() || "_./:-".contains(c);
    let mut found: Vec<String> = Vec::new();
    let mut add = |qualifier: &str| {
        if found.len() < langspan_core::CONTEXT_NAMES
            && !qualifier.bytes().all(|b| b.is_ascii_digit())
            && !["self", "this", "super"].contains(&qualifier)
            && langspan_core::is_qualifier(qualifier)
            && !found.iter().any(|seen| seen == qualifier)
        {
            found.push(qualifier.to_owned());
        }
    };
    for token in scan_prefix(prompt).split(|c: char| !part(c)) {
        let token = token.trim_end_matches(|c: char| ".:-".contains(c));
        let token = token.strip_prefix("./").unwrap_or(token);
        let token = token.trim_start_matches([':', '-']);
        if token.contains('/') {
            add(token);
        } else if let Some((head, _)) = token.rsplit_once("::") {
            head.split("::").for_each(&mut add);
        } else if let Some((head, extension)) = token.rsplit_once('.') {
            if SOURCE_EXTENSIONS.contains(&extension) {
                add(token);
            } else {
                head.split('.').for_each(&mut add);
            }
        }
    }
    found
}

/// A name defined or mentioned in more files than this is too common to identify
/// a prompt's task (issue #945).
const TARGET_FILES: usize = 3;

/// Returns the distinct files where specific code-briefing names are defined,
/// in order found, at most `MAX_PROMPT_TARGETS`.
pub fn prompt_target_paths(matches: &[langspan_core::NameContext]) -> Vec<String> {
    let few_files = |context: &&langspan_core::NameContext| {
        let mut files: Vec<&String> = context.mentioned_in.iter().collect();
        for symbol in &context.definitions {
            if !files.contains(&&symbol.path) {
                files.push(&symbol.path);
            }
        }
        !context.truncated && files.len() <= TARGET_FILES
    };
    let mut paths: Vec<String> = Vec::new();
    for symbol in matches
        .iter()
        .filter(few_files)
        .flat_map(|context| &context.definitions)
    {
        if !paths.contains(&symbol.path) {
            paths.push(symbol.path.clone());
        }
    }
    paths.truncate(langspan_core::MAX_PROMPT_TARGETS);
    paths
}
