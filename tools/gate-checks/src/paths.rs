use crate::py::{char_before, finds_where, is_word, next_char};
use crate::source::inline_scopes;
use crate::{re, re_at};

fn space_end(text: &str, i: usize) -> usize {
    i + re_at!(r"\s*").find(&text[i..]).map_or(0, |m| m.end())
}

fn use_tree(text: &str, i: usize) -> (Vec<Vec<String>>, usize) {
    let mut i = space_end(text, i);
    if text[i..].starts_with('{') {
        let mut out = Vec::new();
        i += 1;
        while i < text.len() && !text[i..].starts_with('}') {
            let (sub, j) = use_tree(text, i);
            out.extend(sub);
            let from = j.max(next_char(text, i)).min(text.len());
            i = from + re_at!(r"[\s,]*").find(&text[from..]).map_or(0, |m| m.end());
        }
        return (out, i + 1);
    }
    let Some(m) = re_at!(r"(\w+)\s*").captures(&text[i..]) else {
        return (vec![Vec::new()], i);
    };
    let end = i + m.get(0).map_or(0, |x| x.end());
    let word = m[1].to_string();
    if text[end..].starts_with("::") {
        let (subs, j) = use_tree(text, end + 2);
        let out = subs
            .into_iter()
            .map(|s| std::iter::once(word.clone()).chain(s).collect())
            .collect();
        return (out, j);
    }
    let rename = re_at!(r"as\s+\w+\s*")
        .find(&text[end..])
        .map(|r| end + r.end());
    (vec![vec![word]], rename.unwrap_or(end))
}

pub fn named_paths(
    text: &str,
    module_path: Option<&[String]>,
    children: &[String],
    prefixes: &[&str],
    limit: usize,
) -> Vec<(usize, Vec<String>)> {
    let mut consumed = 0;
    let scopes = inline_scopes(text);
    let mut out = Vec::new();
    let heads = finds_where(re!(r"\$?(\w+)\s*::\s*"), text, 0, |c| {
        !char_before(text, c.get(0).map_or(0, |m| m.start()))
            .is_some_and(|ch| is_word(ch) || ch == ':')
    });
    for m in heads {
        let whole = m.get(0).map_or(0..0, |x| x.range());
        let head = &m[1];
        if whole.start < consumed {
            continue;
        }
        let scope: Vec<String> = scopes
            .iter()
            .filter(|(s, e, _)| *s < whole.start && whole.start < *e)
            .map(|x| x.2.clone())
            .collect();
        let child = children.iter().any(|c| c == head) && scope.is_empty();
        let base: Vec<String> = if prefixes.contains(&head) {
            Vec::new()
        } else if let Some(module) = module_path
            && (head == "super" || head == "self" || child)
        {
            let mut base: Vec<String> = module.iter().chain(&scope).cloned().collect();
            if child {
                base.push(head.to_string());
            }
            if head == "super" {
                base.pop();
            }
            base
        } else {
            continue;
        };
        let (trees, end) = use_tree(text, whole.end);
        consumed = end;
        for segs in trees {
            let mut path = base.clone();
            for seg in segs {
                if seg == "super" {
                    path.pop();
                } else if seg != "self" {
                    path.push(seg);
                }
            }
            if !path.is_empty() {
                path.truncate(limit);
                out.push((whole.start, path));
            }
        }
    }
    out
}

pub fn normpath(path: &str) -> String {
    let absolute = path.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|p| *p != "..") {
                    parts.pop();
                } else if !absolute {
                    parts.push("..");
                }
            }
            _ => parts.push(part),
        }
    }
    let joined = parts.join("/");
    match (absolute, joined.is_empty()) {
        (true, _) => format!("/{joined}"),
        (false, true) => ".".to_string(),
        _ => joined,
    }
}
