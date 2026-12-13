use super::shell;
use super::{Values, options};
use regex::Regex;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

pub(super) struct Publication {
    pub texts: Vec<(&'static str, String)>,
    pub opaque: bool,
}

enum Action {
    Create,
    Comment,
    Edit,
    Review,
    Close,
}

pub(super) fn publication(
    resolved: &str,
    stdin_bodies: &[String],
    cwd: &Path,
) -> Result<Publication, String> {
    let mut texts = Vec::new();
    let mut opaque = false;
    let mut stdin_at = 0;
    for segment in shell::segments(resolved)? {
        let Some(at) = segment
            .iter()
            .position(|word| super::basename(word).to_lowercase() == "gh")
        else {
            continue;
        };
        let args = &segment[at + 1..];
        let words = options(args, global_flag).1;
        if let Some(action) = kind(&words) {
            collect_work(
                action,
                args,
                cwd,
                stdin_bodies,
                &mut stdin_at,
                &mut texts,
                &mut opaque,
            );
        } else if words.first().is_some_and(|word| word == "api") {
            collect_api(args, cwd, &mut texts, &mut opaque);
        }
    }
    Ok(Publication { texts, opaque })
}

pub(super) fn content_hits(published: &Publication, cwd: &Path) -> Result<Vec<String>, String> {
    let blocklist = blocklist_file(cwd);
    let mut hits = Vec::new();
    for (name, text) in &published.texts {
        hits.extend(crate::content::scan_public_text(
            blocklist.as_deref(),
            name,
            text,
        )?);
    }
    Ok(hits)
}

fn blocklist_file(cwd: &Path) -> Option<PathBuf> {
    if let Some(raw) = std::env::var_os("LANGSPAN_CONTENT_BLOCKLIST") {
        let path = PathBuf::from(raw);
        return path.is_file().then_some(path);
    }
    let mut dir = cwd.to_path_buf();
    loop {
        let candidate = dir.join("scripts/content-blocklist.txt");
        if candidate.is_file() {
            return Some(candidate);
        }
        if !dir.pop() {
            return None;
        }
    }
}

fn global_flag(name: &str) -> Option<Option<&'static str>> {
    Some(match name {
        "-R" | "--repo" | "--hostname" => Some("repo"),
        _ => return None,
    })
}

fn kind(words: &[String]) -> Option<Action> {
    let (first, second) = (words.first()?.as_str(), words.get(1)?.as_str());
    Some(match (first, second) {
        ("issue" | "pr", "create") => Action::Create,
        ("issue" | "pr", "comment") => Action::Comment,
        ("issue" | "pr", "edit") => Action::Edit,
        ("pr", "review") => Action::Review,
        ("issue" | "pr", "close") => Action::Close,
        _ => return None,
    })
}

fn body_flag(name: &str) -> Option<Option<&'static str>> {
    Some(match name {
        "-b" | "--body" => Some("body"),
        "-F" | "--body-file" => Some("body-file"),
        "-t" | "--title" => Some("title"),
        "-R" | "--repo" | "--hostname" => None,
        _ => return None,
    })
}

fn close_body_flag(name: &str) -> Option<Option<&'static str>> {
    Some(match name {
        "-c" | "--comment" => Some("comment"),
        "-b" | "--body" => Some("body"),
        "-F" | "--body-file" => Some("body-file"),
        "-r" | "--reason" | "-R" | "--repo" | "--hostname" => None,
        _ => return None,
    })
}

fn body_label(action: &Action) -> &'static str {
    match action {
        Action::Review => "review",
        Action::Comment | Action::Close => "comment",
        Action::Create | Action::Edit => "body",
    }
}

fn collect_work(
    action: Action,
    args: &[String],
    cwd: &Path,
    stdin_bodies: &[String],
    stdin_at: &mut usize,
    texts: &mut Vec<(&'static str, String)>,
    opaque: &mut bool,
) {
    let table = match action {
        Action::Close => close_body_flag,
        _ => body_flag,
    };
    let (values, _) = options(args, table);
    let label = body_label(&action);
    take_values(&values, "body", label, texts, opaque);
    take_values(&values, "comment", "comment", texts, opaque);
    take_values(&values, "title", "title", texts, opaque);
    if let Some(files) = values.get("body-file") {
        for path in files {
            if path == "-" || path == "/dev/stdin" {
                match stdin_bodies.get(*stdin_at) {
                    Some(text) => {
                        *stdin_at += 1;
                        texts.push((label, text.clone()));
                    }
                    None => *opaque = true,
                }
            } else {
                match read_text(cwd, path) {
                    Ok(text) => texts.push((label, text)),
                    Err(_) => *opaque = true,
                }
            }
        }
    }
    let saw_body = values.contains_key("body") || values.contains_key("body-file");
    if !saw_body && opens_editor(args) {
        *opaque = true;
    }
}

fn take_values(
    values: &Values,
    key: &str,
    label: &'static str,
    texts: &mut Vec<(&'static str, String)>,
    opaque: &mut bool,
) {
    if let Some(items) = values.get(key) {
        for raw in items {
            push_inline(label, raw, texts, opaque);
        }
    }
}

fn opens_editor(args: &[String]) -> bool {
    args.iter().any(|word| {
        matches!(word.as_str(), "-e" | "--editor" | "-w" | "--web")
            || word.starts_with("--editor=")
            || word.starts_with("--web=")
    })
}

fn api_body_flag(name: &str) -> Option<Option<&'static str>> {
    Some(match name {
        "-X" | "--method" => Some("method"),
        "-f" | "-F" | "--field" | "--raw-field" => Some("field"),
        "--input" => Some("input"),
        "-H" | "--header" | "-q" | "--jq" | "-t" | "--template" | "-p" | "--preview"
        | "--hostname" | "--cache" | "--paginate" | "--slurp" | "-i" | "--include" | "-R"
        | "--repo" => None,
        _ => return None,
    })
}

fn collect_api(
    args: &[String],
    cwd: &Path,
    texts: &mut Vec<(&'static str, String)>,
    opaque: &mut bool,
) {
    let (values, words) = options(args, api_body_flag);
    let method = values
        .get("method")
        .and_then(|items| items.last())
        .map(|text| text.to_uppercase())
        .unwrap_or_default();
    if method == "GET" {
        return;
    }
    let graphql = words.iter().any(|word| word == "graphql");
    let fields = field_pairs(&values);
    let query = fields
        .iter()
        .find(|(key, _)| key == "query")
        .map(|(_, value)| value.as_str())
        .unwrap_or("");
    if graphql {
        if !query.to_lowercase().contains("mutation") {
            return;
        }
    } else if method.is_empty() {
        let has_input = values.get("input").is_some_and(|items| !items.is_empty());
        if fields.is_empty() && !has_input {
            return;
        }
    }
    for (key, value) in &fields {
        let label = match key.as_str() {
            "body" => "body",
            "title" => "title",
            "comment" => "comment",
            "query" if graphql => "query",
            _ => continue,
        };
        if let Some(path) = at_file(value) {
            match read_text(cwd, path) {
                Ok(text) => texts.push((label, text)),
                Err(_) => *opaque = true,
            }
        } else {
            push_inline(label, value, texts, opaque);
        }
    }
    if let Some(inputs) = values.get("input") {
        for path in inputs {
            if path == "-" || path == "/dev/stdin" {
                *opaque = true;
            } else {
                match read_text(cwd, path) {
                    Ok(text) => texts.push(("body", text)),
                    Err(ReadFail::Missing) => {}
                    Err(ReadFail::Unreadable) => *opaque = true,
                }
            }
        }
    }
}

fn field_pairs(values: &Values) -> Vec<(String, String)> {
    values
        .get("field")
        .into_iter()
        .flatten()
        .map(|raw| {
            let (key, value) = raw.split_once('=').unwrap_or((raw.as_str(), ""));
            (key.to_string(), value.to_string())
        })
        .collect()
}

fn at_file(value: &str) -> Option<&str> {
    let path = value.strip_prefix('@')?;
    if path.is_empty() || path.starts_with('@') {
        return None;
    }
    (path.contains('/') || path.contains('.')).then_some(path)
}

fn push_inline(
    label: &'static str,
    raw: &str,
    texts: &mut Vec<(&'static str, String)>,
    opaque: &mut bool,
) {
    match concrete(raw) {
        Ok(text) => texts.push((label, text)),
        Err(()) => *opaque = true,
    }
}

fn concrete(raw: &str) -> Result<String, ()> {
    if let Some(body) = first_heredoc_body(raw) {
        return Ok(body);
    }
    if raw.contains("$(") || raw.contains('`') {
        return Err(());
    }
    Ok(raw.to_string())
}

fn first_heredoc_body(text: &str) -> Option<String> {
    static MARK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"<<(-?)[ \t]*(?:'([^'\n]*)'|"([^"\n]*)"|\\?([A-Za-z0-9_.-]+))"#)
            .unwrap_or_else(|error| panic!("{error}"))
    });
    let found = MARK.captures(text)?;
    let delimiter = (2..=4).find_map(|group| found.get(group))?.as_str();
    if delimiter.is_empty() {
        return None;
    }
    let strip = found.get(1).is_some_and(|item| item.as_str() == "-");
    let rest = text.get(found.get(0)?.end()..)?.strip_prefix('\n')?;
    let mut body = Vec::new();
    for line in rest.split('\n') {
        let compare = if strip {
            line.trim_start_matches('\t')
        } else {
            line
        };
        if compare == delimiter {
            return Some(body.join("\n"));
        }
        body.push(line);
    }
    None
}

enum ReadFail {
    Missing,
    Unreadable,
}

fn read_text(cwd: &Path, path: &str) -> Result<String, ReadFail> {
    let full = {
        let path = Path::new(path);
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            cwd.join(path)
        }
    };
    let meta = match std::fs::metadata(&full) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(ReadFail::Missing);
        }
        Err(_) => return Err(ReadFail::Unreadable),
    };
    if !meta.is_file() || meta.len() > 1024 * 1024 {
        return Err(ReadFail::Unreadable);
    }
    std::fs::read_to_string(full).map_err(|_| ReadFail::Unreadable)
}
