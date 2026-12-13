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
        "-f" | "--raw-field" => Some("raw-field"),
        "-F" | "--field" => Some("field"),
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
    let raw = field_pairs(&values, "raw-field");
    let magic = field_pairs(&values, "field");
    let inputs = values.get("input").map(Vec::as_slice).unwrap_or(&[]);
    if !graphql && method.is_empty() && raw.is_empty() && magic.is_empty() && inputs.is_empty() {
        return;
    }
    if graphql && !graphql_write(&raw, &magic, inputs, cwd) {
        return;
    }
    for (key, value) in &raw {
        accept_field(key, value, false, graphql, cwd, texts, opaque);
    }
    for (key, value) in &magic {
        accept_field(key, value, true, graphql, cwd, texts, opaque);
    }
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

fn field_pairs(values: &Values, key: &str) -> Vec<(String, String)> {
    values
        .get(key)
        .into_iter()
        .flatten()
        .map(|raw| {
            let (name, value) = raw.split_once('=').unwrap_or((raw.as_str(), ""));
            (name.to_string(), value.to_string())
        })
        .collect()
}

fn graphql_write(
    raw: &[(String, String)],
    magic: &[(String, String)],
    inputs: &[String],
    cwd: &Path,
) -> bool {
    let writes = |text: &str| text.to_lowercase().contains("mutation");
    if raw
        .iter()
        .any(|(key, value)| key == "query" && writes(value))
    {
        return true;
    }
    if magic.iter().any(|(key, value)| {
        key == "query" && resolved_magic(value, cwd).is_some_and(|text| writes(&text))
    }) {
        return true;
    }
    inputs.iter().any(|path| {
        path != "-" && path != "/dev/stdin" && read_text(cwd, path).is_ok_and(|text| writes(&text))
    })
}

fn publish_label(key: &str, graphql: bool) -> Option<&'static str> {
    let tail = key
        .rsplit(['[', ']', '.'])
        .find(|part| !part.is_empty())
        .unwrap_or(key);
    match tail {
        "body" => Some("body"),
        "title" => Some("title"),
        "comment" => Some("comment"),
        "query" if graphql => Some("query"),
        _ if graphql => Some("body"),
        _ => None,
    }
}

enum Magic<'a> {
    Literal(&'a str),
    File(&'a str),
    Stdin,
}

fn magic_source(value: &str) -> Magic<'_> {
    let Some(rest) = value.strip_prefix('@') else {
        return Magic::Literal(value);
    };
    if rest.is_empty() {
        return Magic::Literal(value);
    }
    if rest.starts_with('@') {
        return Magic::Literal(rest);
    }
    if rest == "-" || rest == "/dev/stdin" {
        return Magic::Stdin;
    }
    Magic::File(rest)
}

fn resolved_magic(value: &str, cwd: &Path) -> Option<String> {
    match magic_source(value) {
        Magic::Literal(text) => Some(text.to_string()),
        Magic::Stdin => None,
        Magic::File(path) => read_text(cwd, path).ok(),
    }
}

fn accept_field(
    key: &str,
    value: &str,
    magic: bool,
    graphql: bool,
    cwd: &Path,
    texts: &mut Vec<(&'static str, String)>,
    opaque: &mut bool,
) {
    let Some(label) = publish_label(key, graphql) else {
        return;
    };
    if !magic {
        push_inline(label, value, texts, opaque);
        return;
    }
    match magic_source(value) {
        Magic::Stdin => *opaque = true,
        Magic::File(path) => match read_text(cwd, path) {
            Ok(text) => texts.push((label, text)),
            Err(_) => *opaque = true,
        },
        Magic::Literal(text) => push_inline(label, text, texts, opaque),
    }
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
