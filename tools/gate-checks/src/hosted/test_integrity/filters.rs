use super::git::{self, R};
use super::json::{self, J};
use crate::py;
use regex::Regex;
use std::collections::BTreeSet;
use std::sync::LazyLock;

pub const NEXTEST_CONFIG: &str = ".config/nextest.toml";
const LAND_CONFIG: &str = ".langspan/land.json";

pub enum Match {
    Quarantine(Option<String>, String),
    Search(Regex),
    Equal(String),
    Glob(Vec<char>),
    Contains(String),
}

pub type Matchers = Vec<(String, Match)>;

static TARGET_DIR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:^|/)(src|tests|benches|examples)/").unwrap_or_else(|e| panic!("{e}"))
});
static BINARY_DIR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:^|/)(?:tests|benches|examples)/([^/]+?)(?:\.rs)?(?:/|$)")
        .unwrap_or_else(|e| panic!("{e}"))
});

fn split_once_ws(s: &str) -> Vec<String> {
    let s = py::lstrip(s);
    if s.is_empty() {
        return Vec::new();
    }
    match s.find(py::is_space) {
        None => vec![s.to_string()],
        Some(i) => {
            let rest = py::lstrip(&s[i..]);
            if rest.is_empty() {
                vec![s[..i].to_string()]
            } else {
                vec![s[..i].to_string(), rest.to_string()]
            }
        }
    }
}

pub fn name_filters(rev: &str) -> R<Option<Matchers>> {
    let found = git::blobs(rev, &[NEXTEST_CONFIG.into(), LAND_CONFIG.into()])?;
    let get = |name: &str| found.iter().find(|(p, _, _)| p == name).map(|(_, _, b)| b);
    let expressions = match get(NEXTEST_CONFIG) {
        Some(bytes) => {
            let Ok(text) = std::str::from_utf8(bytes) else {
                return Ok(None);
            };
            let Some(exprs) = toml_filters(text) else {
                return Ok(None);
            };
            exprs
        }
        None => Vec::new(),
    };
    let land = match get(LAND_CONFIG) {
        Some(bytes) => {
            let text = String::from_utf8_lossy(bytes);
            match json::loads(text.trim_start_matches('\u{feff}')) {
                Ok(v @ J::Obj(_)) => v,
                _ => return Ok(None),
            }
        }
        None => J::Obj(Vec::new()),
    };
    let quarantine = land.get("quarantine");
    let source = match quarantine {
        Some(J::Str(s)) => Some(s.clone()),
        Some(v) if v.truthy() => return Ok(None),
        _ => None,
    };
    let mut quarantined: Vec<Vec<String>> = Vec::new();
    if let Some(q) = source.as_ref().filter(|q| !q.is_empty()) {
        let listed = git::blobs(rev, std::slice::from_ref(q))?;
        if let Some((_, _, body)) = listed.into_iter().find(|(p, _, _)| p == q)
            && !body.is_empty()
        {
            let text = String::from_utf8_lossy(&body);
            let Ok(data) = json::loads(text.trim_start_matches('\u{feff}')) else {
                return Ok(None);
            };
            let Some(J::List(tests)) = data.get("tests") else {
                return Ok(None);
            };
            for entry in tests {
                let Some(J::Str(test)) = entry.get("test") else {
                    return Ok(None);
                };
                quarantined.push(split_once_ws(test));
            }
        }
    }
    let label = source.clone().unwrap_or_else(|| "None".into());
    let mut matchers: Matchers = Vec::new();
    for entry in quarantined {
        let m = match entry.len() {
            2 => Match::Quarantine(Some(entry[0].clone()), entry[1].clone()),
            0 => Match::Quarantine(None, String::new()),
            _ => Match::Quarantine(None, entry[0].clone()),
        };
        matchers.push((label.clone(), m));
    }
    for expression in expressions {
        for found in py::finds(crate::re!(r"\btest\("), &expression, 0) {
            let end_at = found.get(0).map_or(0, |m| m.end());
            let rest = &expression[end_at..];
            let end = if rest.starts_with('/') {
                rest.get(1..)
                    .and_then(|r| r.find("/)"))
                    .map_or(0, |i| i + 2)
            } else {
                rest.find(')').unwrap_or(0)
            };
            if end == 0 {
                return Ok(None);
            }
            let body = py::strip(&rest[..end]);
            let m = if body.starts_with('/') {
                let mut chars = body.chars();
                chars.next();
                chars.next_back();
                let Ok((translated, _)) = py::translate(chars.as_str()) else {
                    return Ok(None);
                };
                let Ok(re) = Regex::new(&translated) else {
                    return Ok(None);
                };
                Match::Search(re)
            } else if let Some(want) = body.strip_prefix('=') {
                Match::Equal(want.to_string())
            } else if let Some(glob) = body.strip_prefix('#') {
                Match::Glob(glob.chars().collect())
            } else {
                Match::Contains(body.trim_start_matches('~').to_string())
            };
            matchers.push((NEXTEST_CONFIG.to_string(), m));
        }
    }
    Ok(Some(matchers))
}

pub fn test_names(path: &str, module: &str, name: &str) -> Vec<String> {
    let mut names = BTreeSet::new();
    let mut starts: Vec<usize> = TARGET_DIR.find_iter(path).map(|m| m.end()).collect();
    if starts.is_empty() {
        starts.push(0);
    }
    let cut = path.len().saturating_sub(3);
    for start in starts {
        let stem = path.get(start..cut.max(start)).unwrap_or("");
        let mut parts: Vec<&str> = stem.split('/').collect();
        while parts
            .last()
            .is_some_and(|p| matches!(*p, "lib" | "main" | "mod"))
        {
            parts.pop();
        }
        parts.extend(module.split("::").filter(|p| !p.is_empty()));
        parts.push(name);
        for i in 0..parts.len() {
            names.insert(parts[i..].join("::"));
        }
    }
    names.into_iter().collect()
}

fn quarantine_match(binary: Option<&str>, listed: &str, name: &str, path: &str) -> bool {
    if listed != name {
        return false;
    }
    let Some(binary) = binary else {
        return true;
    };
    let Some(found) = BINARY_DIR.captures(path) else {
        return true;
    };
    let last = binary
        .split("::")
        .flat_map(|p| p.split('/'))
        .last()
        .unwrap_or("");
    last == &found[1]
}

pub fn glob_match(pattern: &[char], name: &[char]) -> bool {
    let Some((&first, rest)) = pattern.split_first() else {
        return name.is_empty();
    };
    match first {
        '*' => (0..=name.len()).any(|i| glob_match(rest, &name[i..])),
        '?' => !name.is_empty() && glob_match(rest, &name[1..]),
        '[' => {
            let mut j = 0;
            if rest.first() == Some(&'!') {
                j += 1;
            }
            if rest.get(j) == Some(&']') {
                j += 1;
            }
            while j < rest.len() && rest[j] != ']' {
                j += 1;
            }
            if j >= rest.len() {
                return name.first() == Some(&'[') && glob_match(rest, &name[1..]);
            }
            let Some(&c) = name.first() else {
                return false;
            };
            let (negate, class) = match rest[..j].split_first() {
                Some(('!', tail)) => (true, tail),
                _ => (false, &rest[..j]),
            };
            let mut hit = false;
            let mut k = 0;
            while k < class.len() {
                if k + 2 < class.len() && class[k + 1] == '-' {
                    hit |= class[k] <= c && c <= class[k + 2];
                    k += 3;
                } else {
                    hit |= class[k] == c;
                    k += 1;
                }
            }
            hit != negate && glob_match(&rest[j + 1..], &name[1..])
        }
        c => name.first() == Some(&c) && glob_match(rest, &name[1..]),
    }
}

impl Match {
    fn hit(&self, name: &str, path: &str) -> bool {
        match self {
            Match::Quarantine(binary, listed) => {
                quarantine_match(binary.as_deref(), listed, name, path)
            }
            Match::Search(re) => re.is_match(name),
            Match::Equal(want) => name == want,
            Match::Glob(glob) => glob_match(glob, &name.chars().collect::<Vec<_>>()),
            Match::Contains(part) => name.contains(part.as_str()),
        }
    }
}

pub fn filtered(
    matchers: Option<&Matchers>,
    path: &str,
    module: &str,
    name: &str,
) -> R<Option<String>> {
    let Some(matchers) = matchers else {
        return Ok(None);
    };
    let names = test_names(path, module, name);
    for (source, m) in matchers {
        if let Match::Quarantine(None, listed) = m
            && listed.is_empty()
        {
            return Err(git::Fail::Failed(
                "IndexError: list index out of range".into(),
            ));
        }
        if names.iter().any(|n| m.hit(n, path)) {
            return Ok(Some(source.clone()));
        }
    }
    Ok(Some(String::new()))
}

pub fn toml_filters(text: &str) -> Option<Vec<String>> {
    crate::nextest::parse(text)
        .ok()
        .map(|doc| doc.filter_strings())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toml_filters_reads_every_filter_string() {
        let text = "a = 1\n[[p.overrides]]\nfilter = \"test(/x/)\" # c\n[p.ci]\ndefault-filter = \"\"\"\nkind(lib)\n\"\"\"\nq = { filter = 'test(=y)' }\nr = [\"filter\", { filter = \"z\" }]\n";
        assert_eq!(
            toml_filters(text),
            Some(vec![
                "test(/x/)".to_string(),
                "kind(lib)\n".into(),
                "test(=y)".into(),
                "z".into()
            ])
        );
        assert_eq!(toml_filters("filter = \n"), None);
    }

    #[test]
    fn test_names_cover_every_suffix() {
        assert_eq!(
            test_names("tests/cli/main.rs", "m", "t"),
            vec!["cli::m::t", "m::t", "t"]
        );
    }

    #[test]
    fn globs_match_like_fnmatchcase() {
        let g = |p: &str, n: &str| {
            glob_match(
                &p.chars().collect::<Vec<_>>(),
                &n.chars().collect::<Vec<_>>(),
            )
        };
        assert!(g("a*c", "abbc"));
        assert!(g("a?[!x]", "abc"));
        assert!(!g("a[b-d]", "ae"));
        assert!(g("a[", "a["));
    }
}
