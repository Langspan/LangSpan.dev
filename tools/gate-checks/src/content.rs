use crate::py::Re as Regex;
use crate::py::{self, finds};
use crate::re;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;

const SALT: &[u8] = b"langspan-content-check-1:";
const MAX_BYTES: u64 = 1024 * 1024;
const PLACEHOLDERS: [&str; 13] = [
    "user",
    "u",
    "owner",
    "owner2",
    "ownership",
    "me",
    "you",
    "alice",
    "bob",
    "example",
    "runner",
    "name",
    "someone",
];
const USAGE: &str = "usage: gate-checks content [--committed] [--blocklist FILE] [--text-env NAME]... TREE | --entry PHRASE";

fn patterns() -> [(&'static str, &'static Regex); 6] {
    [
        ("agent session link", session_link()),
        (
            "agent sandbox link",
            re!(r"(?i)cursor\.com/agents|/workspace/(?:reports|scratch)"),
        ),
        (
            "earlier repository name",
            re!(r"(?i)langspan/[l]angspan(?:\.g[iİı]t)?(?:[^.a-z0-9_İı-]|$)"),
        ),
        ("externally hosted report link", re!(r"(?i)grok\.bot")),
        (
            "restricted-access wording",
            re!(
                r"(?i)repos[iİı]tory access [iİı]s [r]equ[iİı]red|pr[iİı]vate (?:core )?[r]epos[iİı]tor|requ[iİı]res? (?:source|repos[iİı]tory) access"
            ),
        ),
        (
            "literal live-key-shaped string",
            re!(
                r"(?:sk|rk)_live_[0-9A-Za-z]{8,}|xox[abposr]-[0-9A-Za-z-]{8,}|ghp_[0-9A-Za-z]{8,}|github_pat_[0-9A-Za-z_]{8,}|(?-u:\b)sk-[0-9A-Za-z_-]{8,}|(?-u:\b)npm_[0-9A-Za-z]{16,}(?-u:\b)"
            ),
        ),
    ]
}

fn session_link() -> &'static Regex {
    re!(r"(?i)claude\.a[iİı]/code/sess[iİı]on_")
}

fn trailer() -> &'static Regex {
    re!(r"(?i)^claude-sess[iİı]on:")
}

fn fixes(label: &str) -> Option<&'static str> {
    Some(match label {
        "agent session link" => {
            "public text never links an agent session; delete the URL (a Co-Authored-By trailer may stay)"
        }
        "agent session trailer" => {
            "public text never links an agent session; delete the Claude-Session: line"
        }
        "home directory" => {
            "keep personal home paths out of fixtures, evidence and source; replace with a placeholder such as /Users/owner or /home/user"
        }
        "literal live-key-shaped string" => {
            "keep secrets and tokens out of fixtures, evidence and source; redact or construct test values at run time"
        }
        "subject not in Conventional Commits form" => {
            "reword the subject as type(scope): summary, such as fix(cli): name the missing flag, then amend"
        }
        _ => return None,
    })
}

type Key = [u8; 12];

fn salted() -> &'static Sha256 {
    static SALTED: std::sync::LazyLock<Sha256> = std::sync::LazyLock::new(|| {
        let mut h = Sha256::new();
        h.update(SALT);
        h
    });
    &SALTED
}

fn key(text: &[u8]) -> Key {
    let mut h = salted().clone();
    h.update(text);
    let full = h.finalize();
    let mut out = [0u8; 12];
    out.copy_from_slice(&full[..12]);
    out
}

fn digest(text: &str) -> String {
    key(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn parse_key(hex: &str) -> Option<Key> {
    let b = hex.as_bytes();
    if b.len() != 24
        || !b
            .iter()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(c))
    {
        return None;
    }
    let mut out = [0u8; 12];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

fn words(text: &str) -> Vec<String> {
    finds(re!(r"[a-z0-9]+"), &text.to_lowercase(), 0)
        .iter()
        .map(|m| m[0].to_string())
        .collect()
}

fn entry(phrase: &str) -> Result<String, String> {
    let ws = words(phrase);
    match ws.len() {
        0 => Err("a term needs at least one letter or digit".into()),
        1 => Ok(format!("1 {} {}", ws[0].len(), digest(&ws[0]))),
        n => Ok(format!("{n} 0 {}", digest(&ws.join(" ")))),
    }
}

type Blocklist = (BTreeMap<usize, HashSet<Key>>, BTreeMap<usize, HashSet<Key>>);

fn load_blocklist(path: &str) -> Result<Blocklist, String> {
    let text = py::read_text(Path::new(path))?;
    let (mut singles, mut phrases): Blocklist = Default::default();
    for (n, raw) in text.split_inclusive('\n').enumerate() {
        let line = py::strip(raw.split('#').next().unwrap_or(""));
        if line.is_empty() {
            continue;
        }
        let parts = py::words(line);
        if parts.len() != 3 || !py::is_digits(parts[0]) || !py::is_digits(parts[1]) {
            return Err(format!("{path}:{}: expected 'WORDS LENGTH DIGEST'", n + 1));
        }
        let (count, length) = (
            parts[0].parse::<usize>().unwrap_or(0),
            parts[1].parse::<usize>().unwrap_or(0),
        );
        let digests = if count == 1 {
            singles.entry(length).or_default()
        } else {
            phrases.entry(count).or_default()
        };
        if let Some(k) = parse_key(parts[2]) {
            digests.insert(k);
        }
    }
    if singles.is_empty() && phrases.is_empty() {
        return Err(format!("{path}: the blocklist is empty"));
    }
    Ok((singles, phrases))
}

struct Checker {
    singles: Vec<(usize, HashSet<Key>)>,
    phrases: Vec<(usize, HashSet<Key>)>,
    seen: HashMap<String, bool>,
    hits: Vec<(String, String)>,
    phrase: Vec<u8>,
}

impl Checker {
    fn fork(&self) -> Checker {
        Checker {
            singles: self.singles.clone(),
            phrases: self.phrases.clone(),
            seen: HashMap::new(),
            hits: Vec::new(),
            phrase: Vec::new(),
        }
    }

    fn word_blocked(&mut self, word: &str) -> bool {
        if let Some(&found) = self.seen.get(word) {
            return found;
        }
        let w = word.as_bytes();
        let found = self.singles.iter().any(|(length, digests)| {
            !digests.is_empty()
                && *length <= w.len()
                && (0..=w.len() - length).any(|i| digests.contains(&key(&w[i..i + length])))
        });
        self.seen.insert(word.to_string(), found);
        found
    }

    fn phrase_blocked(&mut self, all: &[(&str, &str)], i: usize) -> bool {
        for (n, digests) in &self.phrases {
            if digests.is_empty() || i + n > all.len() {
                continue;
            }
            self.phrase.clear();
            for (j, (w, _)) in all[i..i + n].iter().enumerate() {
                if j > 0 {
                    self.phrase.push(b' ');
                }
                self.phrase.extend_from_slice(w.as_bytes());
            }
            if digests.contains(&key(&self.phrase)) {
                return true;
            }
        }
        false
    }

    fn lines(&mut self, located: &[(String, &str)]) {
        let lowered: Vec<String> = located.iter().map(|(_, t)| t.to_lowercase()).collect();
        let mut all: Vec<(&str, &str)> = Vec::new();
        for ((place, text), low) in located.iter().zip(&lowered) {
            all.extend(
                finds(re!(r"[a-z0-9]+"), low, 0)
                    .iter()
                    .map(|m| (m.get(0).map_or("", |x| x.as_str()), place.as_str())),
            );
            for m in finds(re!(r"/(?:Users|home)/([A-Za-z0-9._-]+)"), text, 0) {
                if !PLACEHOLDERS.contains(&&m[1]) {
                    self.hits.push((place.clone(), "home directory".into()));
                }
            }
            for (label, pattern) in patterns() {
                if pattern.is_match(text) {
                    self.hits.push((place.clone(), label.into()));
                }
            }
        }
        let mut blocked: Vec<&str> = Vec::new();
        for i in 0..all.len() {
            let (w, place) = all[i];
            if self.word_blocked(w) || self.phrase_blocked(&all, i) {
                blocked.push(place);
            }
        }
        let mut done = BTreeSet::new();
        for place in blocked {
            if done.insert(place) {
                self.hits.push((place.to_string(), "blocked term".into()));
            }
        }
    }

    fn text(&mut self, name: &str, value: &str) {
        let lines: Vec<(String, &str)> = py::splitlines(value)
            .into_iter()
            .enumerate()
            .map(|(n, t)| (format!("{name}:{}", n + 1), t))
            .collect();
        self.lines(&lines);
        for (place, t) in &lines {
            if trailer().is_match(t) {
                self.hits
                    .push((place.clone(), "agent session trailer".into()));
            }
        }
    }
}

fn tree_files(root: &Path, rel: &str, out: &mut Vec<(String, bool)>) {
    let Ok(entries) = std::fs::read_dir(root.join(rel)) else {
        return;
    };
    let (mut names, mut dirs) = (Vec::new(), Vec::new());
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let link = entry.file_type().is_ok_and(|t| t.is_symlink());
        let is_dir = entry.path().is_dir();
        if is_dir && name == ".git" {
            continue;
        }
        if is_dir && !link {
            dirs.push(name.clone());
        }
        names.push((name, link, is_dir));
    }
    names.sort();
    dirs.sort();
    for (name, link, is_dir) in names {
        if link || !is_dir {
            out.push((crate::ws::join_rel(rel, &name), link));
        }
    }
    for d in dirs {
        tree_files(root, &crate::ws::join_rel(rel, &d), out);
    }
}

fn committed_files(root: &str) -> Result<Vec<(String, bool)>, String> {
    let out = Command::new("git")
        .args(["-C", root, "ls-tree", "-rz", "HEAD"])
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!(
            "Command '['git', '-C', '{root}', 'ls-tree', '-rz', 'HEAD']' returned non-zero exit status {}.",
            out.status.code().unwrap_or(1)
        ));
    }
    let mut files = Vec::new();
    for entry in out.stdout.split(|&b| b == 0).filter(|e| !e.is_empty()) {
        let Some(tab) = entry.iter().position(|&b| b == b'\t') else {
            continue;
        };
        let header = String::from_utf8_lossy(&entry[..tab]);
        if header.split_whitespace().nth(1) == Some("blob") {
            let name = String::from_utf8_lossy(&entry[tab + 1..]).into_owned();
            let link = std::fs::symlink_metadata(py::join(root, &name))
                .is_ok_and(|m| m.file_type().is_symlink());
            files.push((name, link));
        }
    }
    Ok(files)
}

fn broken_links(root: &str, rel: &str, text: &str) -> Vec<(usize, String)> {
    let base: PathBuf = py::join(root, rel)
        .parent()
        .map_or_else(|| PathBuf::from(root), Path::to_path_buf);
    let claude = rel.rsplit('/').next() == Some("CLAUDE.md");
    let mut fence = false;
    let mut out = Vec::new();
    for (n, line) in py::splitlines(text).into_iter().enumerate() {
        if line.starts_with("```") {
            fence = !fence;
            continue;
        }
        if fence {
            continue;
        }
        let mut targets: Vec<String> = finds(re!(r"\]\(([^)]+)\)"), line, 0)
            .iter()
            .map(|m| m[1].to_string())
            .collect();
        if claude && re!(r"^@[^ ]+$").is_match(line) {
            targets.push(line[1..].to_string());
        }
        for t in targets {
            let t = t
                .split(' ')
                .next()
                .unwrap_or("")
                .split('#')
                .next()
                .unwrap_or("")
                .to_string();
            if t.is_empty() || t.contains(':') || t.starts_with('<') {
                continue;
            }
            let p = if t.starts_with('/') {
                py::join(root, t.trim_start_matches('/'))
            } else {
                base.join(&t)
            };
            if !p.exists() {
                out.push((n + 1, t));
            }
        }
    }
    out
}

fn check_file(checker: &mut Checker, root: &str, rel: &str, link: bool) {
    let path = py::join(root, rel);
    if link {
        if std::fs::read_link(&path).is_ok_and(|t| t.is_absolute()) {
            checker
                .hits
                .push((rel.to_string(), "symbolic link to an absolute path".into()));
        }
        return;
    }
    let Ok(meta) = std::fs::metadata(&path) else {
        return;
    };
    if meta.len() > MAX_BYTES {
        checker
            .hits
            .push((rel.to_string(), "file over 1 MiB".into()));
        return;
    }
    let Ok(data) = std::fs::read(&path) else {
        return;
    };
    if data[..data.len().min(8192)].contains(&0) {
        return;
    }
    let text = String::from_utf8_lossy(&data);
    let located: Vec<(String, &str)> = py::splitlines(&text)
        .into_iter()
        .enumerate()
        .map(|(n, l)| (format!("{rel}:{}", n + 1), l))
        .collect();
    checker.lines(&located);
    if rel.ends_with(".md") {
        for (n, t) in broken_links(root, rel, &text) {
            checker
                .hits
                .push((format!("{rel}:{n}"), format!("broken relative link {t}")));
        }
    }
}

fn check_tree(checker: &mut Checker, root: &str, files: Vec<(String, bool)>) {
    let workers = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .clamp(1, 4);
    let mut slots: Vec<Vec<(String, String)>> = vec![Vec::new(); files.len()];
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|w| {
                let (files, mut mine) = (&files, checker.fork());
                scope.spawn(move || {
                    let mut out = Vec::new();
                    for (i, (rel, link)) in files.iter().enumerate().skip(w).step_by(workers) {
                        check_file(&mut mine, root, rel, *link);
                        out.push((i, std::mem::take(&mut mine.hits)));
                    }
                    out
                })
            })
            .collect();
        for handle in handles {
            for (i, hits) in handle.join().unwrap_or_default() {
                slots[i] = hits;
            }
        }
    });
    checker.hits.extend(slots.into_iter().flatten());
    match py::read_text(&py::join(root, "LICENSE")) {
        Ok(text) if !text.contains("Apache License") || !text.contains("Version 2.0") => {
            checker
                .hits
                .push(("LICENSE".into(), "not the Apache-2.0 text".into()));
        }
        Ok(_) => {}
        Err(_) => checker.hits.push(("LICENSE".into(), "missing".into())),
    }
}

fn git_text(root: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!(
            "git {} returned non-zero exit status {}.",
            args.join(" "),
            out.status.code().unwrap_or(1)
        ));
    }
    Ok(py::universal_newlines(
        String::from_utf8_lossy(&out.stdout).into_owned(),
    ))
}

fn check_messages(checker: &mut Checker, root: &str) -> Result<(), String> {
    let base = std::env::var("LANGSPAN_GATE_BASE")
        .ok()
        .filter(|b| !b.trim_start_matches('0').is_empty());
    let refs: Vec<String> = match base {
        Some(b) => vec![b],
        None => py::words(&git_text(
            root,
            &[
                &["for-each-ref", "--sort=refname", "--format=%(refname)"][..],
                &crate::rules::common::land_refs(root)
                    .each_ref()
                    .map(String::as_str)[..],
            ]
            .concat(),
        )?)
        .into_iter()
        .map(str::to_string)
        .collect(),
    };
    let Some(first) = refs.first() else {
        return Err("content-check: --committed found no base to compare against, so it would check no commit; fetch origin trunk or set LANGSPAN_GATE_BASE to the target commit".into());
    };
    let tip = std::env::var("LANGSPAN_GATE_TIP")
        .ok()
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| "HEAD".into());
    let log = git_text(
        root,
        &[
            "log",
            "--format=%H %P%x00%B%x01",
            &format!("{first}..{tip}"),
        ],
    )?;
    let subject = re!(
        r#"^(?:(?:feat|fix|perf|build|revert|docs|test|refactor|ci|chore|style)(?:\([^()\s]+\))?!?: \S|Revert ")"#
    );
    for record in log.split('\x01') {
        let record = record.trim_matches('\n');
        let (ids, body) = record.split_once('\0').unwrap_or((record, ""));
        let parts = py::words(ids);
        let Some(sha) = parts.first() else {
            continue;
        };
        let sha = &sha[..sha.len().min(12)];
        if parts.len() <= 2 && !subject.is_match(body) {
            checker.hits.push((
                format!("commit {sha}:1"),
                "subject not in Conventional Commits form".into(),
            ));
        }
        for (n, t) in py::splitlines(body).into_iter().enumerate() {
            if session_link().is_match(t) {
                checker.hits.push((
                    format!("commit {sha}:{}", n + 1),
                    "agent session link".into(),
                ));
            }
            if trailer().is_match(t) {
                checker.hits.push((
                    format!("commit {sha}:{}", n + 1),
                    "agent session trailer".into(),
                ));
            }
        }
    }
    Ok(())
}

pub fn main(argv: &[String]) -> i32 {
    let mut args: Vec<String> = argv[1..].to_vec();
    if args.len() == 2 && args[0] == "--entry" {
        return match entry(&args[1]) {
            Ok(line) => {
                println!("{line}");
                0
            }
            Err(e) => {
                eprintln!("ValueError: {e}");
                1
            }
        };
    }
    let committed = args.first().is_some_and(|a| a == "--committed");
    if committed {
        args.remove(0);
    }
    let (mut envs, mut blocklist) = (Vec::new(), None);
    while args.len() >= 2 && (args[0] == "--text-env" || args[0] == "--blocklist") {
        if args[0] == "--text-env" {
            envs.push(args[1].clone());
        } else {
            blocklist = Some(args[1].clone());
        }
        args.drain(..2);
    }
    if args.len() != 1 || !Path::new(&args[0]).is_dir() {
        eprintln!("{USAGE}");
        return 2;
    }
    let root = args[0].clone();
    let Some(blocklist) = blocklist else {
        eprintln!(
            "gate-checks content: --blocklist FILE is required; pass the blocklist of the checkout whose checker runs, never one from the tree being checked"
        );
        return 2;
    };
    let (singles, phrases) = match load_blocklist(&blocklist) {
        Ok(lists) => lists,
        Err(e) => {
            eprintln!("content-check: cannot read the blocklist: {e}");
            return 2;
        }
    };
    let mut checker = Checker {
        singles: singles.into_iter().collect(),
        phrases: phrases.into_iter().collect(),
        seen: HashMap::new(),
        hits: Vec::new(),
        phrase: Vec::new(),
    };
    let files = if committed {
        match committed_files(&root) {
            Ok(files) => files,
            Err(e) => {
                eprintln!("{e}");
                return 1;
            }
        }
    } else {
        let mut files = Vec::new();
        tree_files(Path::new(&root), "", &mut files);
        files
    };
    check_tree(&mut checker, &root, files);
    if committed && let Err(e) = check_messages(&mut checker, &root) {
        eprintln!("{e}");
        return 1;
    }
    for name in envs {
        let Ok(value) = std::env::var(&name) else {
            eprintln!("content-check: environment variable {name} is not set");
            return 2;
        };
        checker.text(&name, &value);
    }
    let mut out = String::new();
    for (place, label) in &checker.hits {
        let fix = fixes(label).map(|f| format!("; {f}")).unwrap_or_default();
        out.push_str(&format!("{place}: {label}{fix}\n"));
    }
    if checker.hits.is_empty() {
        out.push_str("content-check: clean\n");
        py::emit(&out, "");
        return 0;
    }
    py::emit(
        &out,
        &format!("content-check: {} hit(s)\n", checker.hits.len()),
    );
    1
}

pub(crate) fn scan_public_text(
    blocklist: Option<&Path>,
    name: &str,
    value: &str,
) -> Result<Vec<String>, String> {
    let (singles, phrases) = match blocklist {
        Some(path) => {
            let (singles, phrases) = load_blocklist(&path.to_string_lossy())?;
            (singles.into_iter().collect(), phrases.into_iter().collect())
        }
        None => (Vec::new(), Vec::new()),
    };
    let mut checker = Checker {
        singles,
        phrases,
        seen: HashMap::new(),
        hits: Vec::new(),
        phrase: Vec::new(),
    };
    checker.text(name, value);
    Ok(checker
        .hits
        .iter()
        .map(|(place, label)| {
            let fix = fixes(label).map(|f| format!("; {f}")).unwrap_or_default();
            format!("{place}: {label}{fix}")
        })
        .collect())
}
