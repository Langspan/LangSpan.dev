use super::{Scratch, option_table};
use std::{collections::BTreeSet, fmt, fs, path::Path};

const WEBSITE_DOC_URLS_AT_00F875C: &[&str] = &[
    "docs/adr/0006-remote-awareness-through-git-refs.md",
    "docs/adr/0043-coordination-protocol.md",
    "docs/adr/0046-shared-checkout-by-default.md",
    "docs/common-tasks.md",
    "docs/common-tasks.md#rename-a-function-and-its-calls",
    "docs/concepts/commit-mine.md",
    "docs/concepts/how-langspan-works.md",
    "docs/concepts/land-and-promote.md",
    "docs/concepts/limits.md",
    "docs/concepts/message-delivery.md",
    "docs/concepts/shared-checkout.md",
    "docs/concepts/value-view.md",
    "docs/evidence/codex-real-host/README.md",
    "docs/evidence/demo/README.md",
    "docs/evidence/k1-private-decision/README.md",
    "docs/evidence/k1-shared-checkout-n10/README.md",
    "docs/evidence/m4-briefing/README.md",
    "docs/evidence/two-machine/README.md",
    "docs/IMPLEMENTATION_STATUS.md",
    "docs/install.md",
    "docs/mission.md",
    "docs/protocol/embedding.md",
    "docs/protocol/README.md",
    "docs/protocol/README.md#conformance-suite",
    "docs/protocol/README.md#status",
    "docs/protocol/vectors/admission.json",
    "docs/quickstart.md",
    "docs/quickstart.md#remove-langspan",
    "docs/reference-overview.md#current-availability",
    "docs/reference/what-leaves-your-machine.md",
    "docs/security/threat-model.md",
    "docs/troubleshooting.md",
    "docs/usage.md",
    "docs/usage.md#connect-a-native-agent",
    "docs/usage.md#error-codes",
    "docs/usage/automatic-peer-briefings.md",
    "docs/usage/checks-and-landing.md",
    "docs/usage/checks-and-landing.md#automatic-checks-after-a-sessions-writes",
    "docs/usage/checks-and-landing.md#land-your-own-commits-under-the-repositorys-gate",
    "docs/usage/checks-and-landing.md#tests-that-flip-on-unchanged-code",
    "docs/usage/collisions.md",
    "docs/usage/commits-in-a-shared-checkout.md",
    "docs/usage/commits-in-a-shared-checkout.md#hold-a-commit-made-outside-an-agent-shell",
    "docs/usage/commits-in-a-shared-checkout.md#keep-the-checkout-current-with-the-integration-branch",
    "docs/usage/commits-in-a-shared-checkout.md#ship-your-commits-to-a-pull-request-branch",
    "docs/usage/commits-in-a-shared-checkout.md#take-over-an-ended-sessions-uncommitted-work",
    "docs/usage/configuration-and-limits.md",
    "docs/usage/configuration-and-limits.md#retention",
    "docs/usage/connect-a-native-agent.md",
    "docs/usage/connect-a-native-agent.md#a-langspan-block-in-the-repositorys-agentsmd",
    "docs/usage/connect-a-native-agent.md#a-status-line-in-claude-code",
    "docs/usage/connect-a-native-agent.md#one-project",
    "docs/usage/coordination-policies.md",
    "docs/usage/desktop-notices.md",
    "docs/usage/dispatch-agents.md",
    "docs/usage/git-trouble.md",
    "docs/usage/look-up-symbols-and-affected-files.md",
    "docs/usage/look-up-symbols-and-affected-files.md#check-before-a-write-on-a-host-without-hooks",
    "docs/usage/mcp.md",
    "docs/usage/move-switch-and-remove-a-workspace.md",
    "docs/usage/recap-notes-and-messages.md",
    "docs/usage/recap-notes-and-messages.md#messages-and-handoffs",
    "docs/usage/recap-notes-and-messages.md#notes-about-a-definition",
    "docs/usage/recap-notes-and-messages.md#standing-decisions",
    "docs/usage/recap-notes-and-messages.md#the-trail-a-session-leaves-when-it-ends",
    "docs/usage/recap-notes-and-messages.md#what-happened-since-the-last-session",
    "docs/usage/refusals-this-month.md",
    "docs/usage/retries-and-recovery.md",
    "docs/usage/set-up-in-one-command.md",
    "docs/usage/share-context-through-a-git-remote.md",
    "docs/usage/start-the-coordinator.md",
    "docs/usage/the-coordination-report.md",
    "docs/usage/the-day-so-far.md",
    "docs/usage/the-live-dashboard.md",
    "docs/usage/tokens-per-merged-change.md",
    "docs/usage/tokens-per-session.md",
    "docs/usage/try-the-coordination-loop-with-the-cli.md",
    "docs/usage/wake-an-agent.md",
];

const STUBS: &[(&str, &[&str])] = &[
    (
        "docs/reference-overview.md",
        &[
            "Detailed product reference",
            "What your agent actually sees",
            "Connect a native agent",
            "One project",
            "Current availability",
        ],
    ),
    ("docs/usage/install-a-release.md", &["Install a release"]),
];
const NOT_YET_CLEAN: &[(&str, &str)] = &[
    ("docs/concepts/land-and-promote.md", "banned"),
    ("docs/concepts/message-delivery.md", "banned"),
    ("docs/hosts/antigravity.md", "banned"),
    ("docs/hosts/claude-code.md", "banned"),
    ("docs/hosts/cursor.md", "banned"),
    ("docs/reference/what-leaves-your-machine.md", "banned"),
    ("docs/usage/automatic-peer-briefings.md", "banned"),
    ("docs/usage/checks-and-landing.md", "banned"),
    ("docs/usage/connect-a-native-agent.md", "banned"),
    ("docs/usage/dispatch-agents.md", "banned"),
    ("docs/usage/look-up-symbols-and-affected-files.md", "banned"),
    ("docs/usage/mcp.md", "banned"),
    ("docs/usage/recap-notes-and-messages.md", "banned"),
    ("docs/usage/refusals-this-month.md", "banned"),
    ("docs/usage/share-context-through-a-git-remote.md", "banned"),
    ("docs/usage/start-a-swarm.md", "banned"),
    ("docs/usage/start-the-coordinator.md", "banned"),
    ("docs/usage/the-coordination-report.md", "banned"),
    ("docs/usage/the-day-so-far.md", "banned"),
    ("docs/usage/tokens-per-merged-change.md", "banned"),
    (
        "docs/usage/try-the-coordination-loop-with-the-cli.md",
        "banned",
    ),
];

const DENY: &[&str] = &[
    "setup",
    "install",
    "uninstall",
    "daemon",
    "mcp",
    "hook",
    "hooks",
    "live",
    "dashboard",
    "demo",
    "swarm",
    "task",
    "review",
    "dispatch",
    "promote",
    "ship",
    "wake",
    "notify",
    "remote",
    "report touches",
    "catch-up",
    "land",
    "land-queue",
    "land-cancel",
];
const PLACEHOLDERS: &[(&str, &str)] = &[
    ("ROOT", "ROOT"),
    ("HOME2", "HOME2"),
    ("STATE", "STATE"),
    ("BLOB", "BLOB"),
    ("TREE", "TREE"),
    ("PID", "PID"),
    ("REQUEST", "REQUEST"),
    ("COMMAND", "status"),
    ("WORKSPACE", "w"),
    ("WS", "w"),
    ("SESSION", "s1"),
    ("LEAD", "s1"),
    ("ID", "r1"),
    ("N", "1"),
    ("SECONDS", "1"),
    ("MS", "1"),
    ("COUNT", "1"),
    ("SEQ", "1"),
    ("NEW_ROOT", "ROOT"),
    ("PATH", "ROOT"),
    ("DIR", "ROOT"),
    ("REPO", "ROOT"),
    ("FILE", "ROOT/file"),
    ("BRANCH", "main"),
    ("TIME", "2026-01-01T00:00:00Z"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Check {
    Command,
    Banned,
    Anchor,
    Alignment,
}

impl Check {
    fn name(self) -> &'static str {
        match self {
            Self::Command => "command",
            Self::Banned => "banned",
            Self::Anchor => "anchor",
            Self::Alignment => "alignment",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Finding {
    page: String,
    line: usize,
    check: Check,
    detail: String,
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}:{} [{}] {}",
            self.page,
            self.line,
            self.check.name(),
            self.detail
        )
    }
}

struct Variant {
    words: Vec<String>,
    synopsis_flags: Vec<String>,
}

fn markdown_lines(text: &str) -> impl Iterator<Item = (usize, Option<&str>, &str)> {
    let mut fence: Option<(char, usize, &str)> = None;
    text.lines().enumerate().filter_map(move |(i, line)| {
        let trimmed = line.trim_start();
        if let Some(marker @ ('~' | '`')) = trimmed.chars().next() {
            let length = trimmed.chars().take_while(|c| *c == marker).count();
            let rest = trimmed[length..].trim();
            if length >= 3 {
                match fence {
                    None => {
                        fence =
                            Some((marker, length, rest.split_whitespace().next().unwrap_or("")));
                        return None;
                    }
                    Some((open, min, _)) if open == marker && length >= min && rest.is_empty() => {
                        fence = None;
                        return None;
                    }
                    _ => {}
                }
            }
        }
        Some((i + 1, fence.map(|(_, _, lang)| lang), line))
    })
}

fn command_lines(text: &str) -> Vec<(usize, String)> {
    let mut commands = Vec::new();
    let mut lines = markdown_lines(text).peekable();
    while let Some((start, lang, line)) = lines.next() {
        if !matches!(
            lang,
            Some("sh" | "bash" | "shell" | "console" | "text" | "zsh" | "")
        ) {
            continue;
        }
        let line = line.trim();
        let prompted = line.strip_prefix("$ ").or_else(|| line.strip_prefix("% "));
        let line = prompted.unwrap_or(line).trim_start();
        let mut words = line.split_whitespace();
        let Some(binary) = words.next() else { continue };
        if binary.rsplit('/').next() != Some("langspan")
            || (lang == Some("console") && prompted.is_none())
            || (lang == Some("text")
                && prompted.is_none()
                && words.next().is_some_and(|w| {
                    !w.starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '-' | '['))
                }))
        {
            continue;
        }
        let mut command = line[binary.len() - "langspan".len()..].to_owned();
        let mut end = start;
        while command.ends_with('\\') {
            let Some((n, _, next)) = lines.next_if(|(n, l, _)| *n == end + 1 && *l == lang) else {
                break;
            };
            command.pop();
            command.push(' ');
            command.push_str(next.trim());
            end = n;
        }
        commands.push((start, command));
    }
    commands
}

enum Token {
    Word(String),
    Open,
    Close,
    Pipe,
}

fn tokens(mut input: &str) -> Result<Vec<Token>, String> {
    let mut result = Vec::new();
    let mut word = String::new();
    let mut started = false;
    let mut quote = None;
    let mut group_depth = 0usize;
    while let Some(c) = input.chars().next() {
        input = &input[c.len_utf8()..];
        if c == '\\' && quote != Some('\'') {
            let escaped = input.chars().next().ok_or("unfinished escape")?;
            input = &input[escaped.len_utf8()..];
            word.push(escaped);
        } else if quote == Some(c) {
            quote = None;
        } else if quote.is_some() {
            word.push(c);
        } else if matches!(c, '\'' | '"') {
            quote = Some(c);
        } else if c == '<'
            && let Some((name, rest)) = input.split_once('>')
            && !name.is_empty()
            && !name.contains(char::is_whitespace)
        {
            word.push('x');
            input = rest;
        } else if matches!(c, '{' | '(')
            && let Some((body, rest)) = input.split_once(if c == '{' { '}' } else { ')' })
            && body.contains('|')
            && !body.contains(char::is_whitespace)
        {
            word.push_str(body.split('|').next().unwrap());
            input = rest;
        } else if matches!(c, ';' | '&' | '>' | '<')
            || (c == '|'
                && (input.starts_with('|')
                    || (group_depth == 0 && !input.trim_start().starts_with('-'))))
            || (!started && (c == '#' || (c == '2' && input.starts_with('>'))))
        {
            break;
        } else if c.is_whitespace() || matches!(c, '[' | ']' | '|') {
            if started {
                result.push(Token::Word(std::mem::take(&mut word)));
                started = false;
            }
            match c {
                '[' => {
                    group_depth += 1;
                    result.push(Token::Open)
                }
                ']' => {
                    group_depth = group_depth.saturating_sub(1);
                    result.push(Token::Close)
                }
                '|' => result.push(Token::Pipe),
                _ => {}
            }
            continue;
        } else {
            word.push(c);
        }
        started = true;
    }
    if quote.is_some() {
        return Err("unfinished quote".into());
    }
    if started {
        result.push(Token::Word(word))
    }
    Ok(result)
}

fn normalize(word: &str) -> String {
    if let Some((flag, value)) = word.split_once('=')
        && flag.starts_with("--")
    {
        return format!("{flag}={}", normalize(value));
    }
    if word == "~" || word.starts_with("~/") {
        return format!("$HOME{}", &word[1..]);
    }
    if word.contains('$') || word.contains('<') || word.contains('{') {
        let mut output = String::new();
        let mut rest = word;
        while let Some(index) = rest.find(['$', '<', '{']) {
            output.push_str(&rest[..index]);
            rest = &rest[index..];
            let var = rest.starts_with('$');
            let tail = if var { &rest[1..] } else { rest };
            let name;
            if let Some((inner, suffix)) = tail
                .strip_prefix('{')
                .and_then(|s| s.split_once('}'))
                .filter(|(name, _)| {
                    !name.is_empty()
                        && name
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                })
                .or_else(|| tail.strip_prefix('<').and_then(|s| s.split_once('>')))
            {
                name = inner;
                rest = suffix;
            } else if var {
                let len = tail
                    .bytes()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == b'_')
                    .count();
                name = &tail[..len];
                rest = &tail[len..];
            } else {
                output.push(rest.chars().next().unwrap());
                rest = &rest[1..];
                continue;
            }
            output.push_str(if var && name == "HOME" { "$HOME" } else { "x" });
        }
        output.push_str(rest);
        return output;
    }
    word.split('/')
        .map(|part| {
            let name = part.strip_suffix("...").unwrap_or(part);
            if let Some((_, value)) = PLACEHOLDERS.iter().find(|(key, _)| *key == name) {
                value.to_string()
            } else if name.len() >= 2
                && name.as_bytes()[0].is_ascii_uppercase()
                && name
                    .bytes()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
            {
                name.to_ascii_lowercase()
            } else {
                part.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn variants(line: &str) -> Result<Vec<Variant>, String> {
    let tokens = tokens(line)?.into_iter().skip(1);
    let mut sides = vec![Vec::new()];
    let mut depth = 0usize;
    let mut flags = Vec::new();
    for token in tokens {
        match token {
            Token::Open => depth += 1,
            Token::Close => depth = depth.checked_sub(1).ok_or("unexpected closing bracket")?,
            Token::Pipe if depth == 0 => {
                let prefix = sides[0]
                    .iter()
                    .take_while(|w: &&String| !w.starts_with('-'))
                    .cloned()
                    .collect();
                sides.push(prefix);
            }
            Token::Word(w) if depth > 0 && w.starts_with('-') => flags.push(w),
            Token::Word(w) if depth == 0 && w != "..." => {
                sides.last_mut().unwrap().push(normalize(&w))
            }
            _ => {}
        }
    }
    if depth > 0 {
        return Err("unclosed synopsis group".into());
    }
    Ok(sides
        .into_iter()
        .map(|words| Variant {
            words,
            synopsis_flags: flags.clone(),
        })
        .collect())
}

fn static_check(variant: &Variant) -> Option<String> {
    let words = &variant.words;
    let options = words.iter().take_while(|w| w.as_str() != "--");
    for flag in options
        .clone()
        .filter(|w| w.starts_with("--") || matches!(w.as_str(), "-m" | "-h"))
        .chain(&variant.synopsis_flags)
    {
        let name = flag.split('=').next().unwrap();
        if (name != "--version" || words.as_slice() != ["--version"])
            && !option_table::OPTIONS
                .iter()
                .any(|(known, _)| *known == name)
        {
            return Some(format!("unknown option {name}"));
        }
    }
    let mut command = command_path(words);
    let first = command.next()?;
    let second = command.next();
    let accepted_forms_missing_from_option_table = ["git-hook remove"];
    let forms: Vec<_> = option_table::COMMANDS
        .iter()
        .copied()
        .chain(accepted_forms_missing_from_option_table)
        .map(|f| f.split_whitespace().collect::<Vec<_>>())
        .filter(|f| f[0] == first)
        .collect();
    let subs: BTreeSet<_> = forms
        .iter()
        .filter_map(|f| f.get(1).copied())
        .filter(|s| {
            s.len() >= 3
                && s.as_bytes()[0].is_ascii_lowercase()
                && s.bytes().all(|c| c.is_ascii_lowercase() || c == b'-')
        })
        .collect();
    let candidates = forms.iter().filter(|f| {
        subs.len() < 2 || !f.get(1).is_some_and(|s| subs.contains(s)) || f.get(1).copied() == second
    });
    let Some(best) = candidates.max_by_key(|f| {
        (
            f.iter()
                .zip(words.iter().skip_while(|w| w.as_str() != first))
                .take_while(|(a, b)| **a == b.as_str())
                .count(),
            std::cmp::Reverse(f.len()),
        )
    }) else {
        return Some("unknown or incomplete command".into());
    };
    if best.contains(&"--request-id")
        && !options
            .clone()
            .any(|w| w.split('=').next() == Some("--request-id"))
    {
        return Some("mutation without --request-id".into());
    }
    None
}

fn command_path(words: &[String]) -> impl Iterator<Item = &str> {
    let mut words = words.iter().map(String::as_str);
    std::iter::from_fn(move || {
        loop {
            let word = words.next()?;
            if !word.starts_with('-') {
                return Some(word);
            }
            if option_table::OPTIONS
                .iter()
                .any(|&(known, value)| known == word && value.is_some())
            {
                words.next();
            }
        }
    })
}

fn denied(words: &[String]) -> bool {
    let path: Vec<_> = command_path(words).take(2).collect();
    (path.is_empty() && !matches!(words, [w] if matches!(w.as_str(),"--help" | "-h" | "--version")))
        || DENY.iter().any(|command| {
            path.iter()
                .copied()
                .take(command.split_whitespace().count())
                .eq(command.split_whitespace())
        })
        || words.iter().any(|w| {
            let value = w
                .strip_prefix("--")
                .and_then(|flag| flag.split_once('='))
                .map_or(w.as_str(), |(_, value)| value);
            value.starts_with(['/', '~'])
                || value.split('/').any(|part| part == "..")
                || matches!(
                    w.split('=').next().unwrap(),
                    "--" | "--apply"
                        | "--allow-network"
                        | "--sync"
                        | "--submit"
                        | "--open"
                        | "--follow"
                )
        })
}

#[cfg(unix)]
const ENVIRONMENT_FAILURE_PREFIXES: &[&str] = &[
    "coordination unavailable: ",
    "no session is running this command through its shell tool in the state directory ",
    "git rev-parse --path-format=absolute --show-toplevel --absolute-git-dir failed (exit status: 128). Git said: fatal: not a git repository",
    "could not verify the event log: no coordination store at ",
    "could not replay the event log: no coordination store",
    "cannot read --units ",
    "no recipe tidy: write its steps as a JSON array to ",
    "no Claude Code transcripts at ",
];

#[cfg(unix)]
fn parse_refusal(stderr: &str) -> Option<String> {
    for line in stderr.lines().filter(|line| !line.trim().is_empty()) {
        let json = serde_json::from_str::<serde_json::Value>(line).ok();
        let message = json
            .as_ref()
            .and_then(|v| v["message"].as_str())
            .or_else(|| line.strip_prefix("langspan commit --mine: "))
            .or_else(|| line.strip_prefix("langspan commit --shared: "))
            .or_else(|| line.strip_prefix("langspan land: "));
        let Some(message) = message else {
            return Some(line.to_owned());
        };
        if !ENVIRONMENT_FAILURE_PREFIXES
            .iter()
            .any(|prefix| message.starts_with(prefix))
        {
            return Some(message.to_owned());
        }
    }
    None
}

#[cfg(unix)]
fn output_refusal(output: &std::process::Output) -> Option<String> {
    if output.status.success() {
        return None;
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    if output.status.code().is_none() {
        return Some(output.status.to_string());
    }
    if output.status.code() == Some(1)
        && stderr.lines().all(|line| {
            line.trim().is_empty()
                || serde_json::from_str::<serde_json::Value>(line).is_ok_and(|v| {
                    matches!(
                        v["level"].as_str(),
                        Some("trace" | "debug" | "info" | "warn")
                    )
                })
        })
    {
        let stdout = String::from_utf8_lossy(&output.stdout);
        if (stdout.lines().any(|line| line.starts_with("FIX "))
            && stdout
                .lines()
                .last()
                .is_some_and(|line| line.ends_with(" thing(s) need attention.")))
            || serde_json::from_str::<serde_json::Value>(&stdout).is_ok_and(|v| {
                v["findings"].is_array() && v["problems"].as_u64().is_some_and(|n| n > 0)
            })
        {
            return None;
        }
    }
    if stderr.trim().is_empty() {
        return Some(format!("{} without an error message", output.status));
    }
    parse_refusal(&stderr)
}

fn finding(page: &str, line: usize, check: Check, detail: impl Into<String>) -> Finding {
    Finding {
        page: page.into(),
        line,
        check,
        detail: detail.into(),
    }
}

fn describes_retired_host(lines: &[&str], n: usize) -> bool {
    let mut start = n;
    let mut end = n + 1;
    if heading(lines[n]).is_some() {
        while end < lines.len() && lines[end].trim().is_empty() {
            end += 1;
        }
    } else {
        while start > 0 && !lines[start - 1].trim().is_empty() {
            start -= 1;
        }
    }
    while end < lines.len() && !lines[end].trim().is_empty() && heading(lines[end]).is_none() {
        end += 1;
    }
    let paragraph = lines[start..end]
        .iter()
        .map(|l| l.trim())
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    ["removed", "no longer", "retired"]
        .iter()
        .any(|term| paragraph.contains(term))
}

fn banned(page: &str, text: &str) -> Vec<Finding> {
    let mut findings = Vec::new();
    let word_char = |c: char| c.is_alphanumeric() || c == '_';
    let lines: Vec<_> = text.lines().collect();
    for (n, &line) in lines.iter().enumerate() {
        let lower = line.to_ascii_lowercase();
        let mut report = |s: &str| findings.push(finding(page, n + 1, Check::Banned, s));
        for phrase in [
            "trunk",
            "unreleased",
            "in development on main",
            "only main offers",
            "on main",
        ] {
            for (i, _) in lower.match_indices(phrase) {
                let end = i + phrase.len();
                let before = &line[..i];
                if before.ends_with(word_char) || line[end..].starts_with(word_char) {
                    continue;
                }
                if phrase == "trunk" && lower[end..].starts_with("-red") {
                    continue;
                }
                if phrase == "on main" {
                    let mut prefix = before.trim_start();
                    if let Some((num, tail)) = prefix.split_once(". ")
                        && !num.is_empty()
                        && num.bytes().all(|b| b.is_ascii_digit())
                    {
                        prefix = tail
                    }
                    while let Some(tail) = ["- ", "* ", "> ", "**", "("]
                        .iter()
                        .find_map(|s| prefix.strip_prefix(s))
                    {
                        prefix = tail.trim_start()
                    }
                    if &line[i..end] != "On main"
                        || !(prefix.is_empty() || before.ends_with(". ") || before.ends_with(": "))
                    {
                        continue;
                    }
                }
                report(&line[i..end]);
            }
        }
        if page != "docs/usage/build-from-source.md" {
            for (_, s) in line.match_indices("./target/release/langspan") {
                report(s)
            }
        }
        if line.contains("Gemini CLI") && !describes_retired_host(&lines, n) {
            for (_, s) in line.match_indices("Gemini CLI") {
                report(s)
            }
        }
    }
    findings
}

fn heading(line: &str) -> Option<&str> {
    let line = line.trim();
    let len = line.bytes().take_while(|b| *b == b'#').count();
    ((1..=6).contains(&len) && (line.len() == len || line[len..].starts_with(char::is_whitespace)))
        .then(|| line[len..].trim().trim_end_matches('#').trim_end())
}

fn outside_code(line: &str) -> String {
    let mut output = String::new();
    let mut rest = line;
    while let Some((before, span)) = rest.split_once('`') {
        output.push_str(before);
        let extra = span.bytes().take_while(|b| *b == b'`').count();
        let mut tail = &span[extra..];
        loop {
            let Some(at) = tail.find('`') else {
                output.push_str(&rest[before.len()..before.len() + 1 + extra]);
                rest = &span[extra..];
                break;
            };
            let run = tail[at..].bytes().take_while(|b| *b == b'`').count();
            tail = &tail[at + run..];
            if run == extra + 1 {
                let length = 1 + span.len() - tail.len();
                output.extend(
                    rest[before.len()..before.len() + length]
                        .bytes()
                        .map(|b| if b == b'\n' { '\n' } else { ' ' }),
                );
                rest = tail;
                break;
            }
        }
    }
    output.push_str(rest);
    output
}

fn link_targets(line: &str) -> impl Iterator<Item = &str> {
    line.match_indices("](").filter_map(|(at, _)| {
        let tail = &line[at + 2..];
        let mut depth = 0;
        for (i, c) in tail.char_indices() {
            match c {
                ')' if depth == 0 => {
                    return tail[..i]
                        .split_whitespace()
                        .next()
                        .map(|s| s.trim_matches(['<', '>']));
                }
                ')' => depth -= 1,
                '(' => depth += 1,
                _ => {}
            }
        }
        None
    })
}

fn prose_links(text: &str) -> Vec<(usize, String)> {
    let lines: Vec<_> = markdown_lines(text)
        .filter(|(_, lang, line)| lang.is_none() && !line.trim().is_empty())
        .collect();
    let mut links = Vec::new();
    for block in lines.chunk_by(|left, right| left.0 + 1 == right.0) {
        if !block.iter().any(|(_, _, line)| line.contains("](")) {
            continue;
        }
        let paragraph = block
            .iter()
            .map(|(_, _, line)| *line)
            .collect::<Vec<_>>()
            .join("\n");
        for (offset, line) in outside_code(&paragraph).lines().enumerate() {
            links.extend(link_targets(line).map(|link| (block[0].0 + offset, link.to_owned())));
        }
    }
    links
}

fn slugs(text: &str) -> BTreeSet<String> {
    let mut result = BTreeSet::new();
    let mut used = BTreeSet::new();
    for (_, _, line) in markdown_lines(text).filter(|(_, lang, _)| lang.is_none()) {
        if let Some(title) = heading(line) {
            let mut title = title.to_string();
            while let Some((at, _)) = title.match_indices("](").next() {
                let Some(end) = title[at + 2..].find(')') else {
                    break;
                };
                title.replace_range(at..at + 3 + end, "");
            }
            let base: String = title
                .to_lowercase()
                .chars()
                .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
                .map(|c| if c == ' ' { '-' } else { c })
                .collect();
            let mut slug = base.clone();
            let mut duplicate = 0;
            while !used.insert(slug.clone()) {
                duplicate += 1;
                slug = format!("{base}-{duplicate}")
            }
            result.insert(slug);
        }
        if line.contains('<') {
            let plain = outside_code(line);
            for tag in plain
                .split('<')
                .skip(1)
                .filter_map(|part| part.split_once('>').map(|(tag, _)| tag))
            {
                for attr in ["id=\"", "name=\""] {
                    for (at, _) in tag.match_indices(attr) {
                        if tag[..at].ends_with(char::is_whitespace)
                            && let Some((value, _)) = tag[at + attr.len()..].split_once('"')
                        {
                            result.insert(value.to_owned());
                        }
                    }
                }
            }
        }
    }
    result
}

fn decode(fragment: &str) -> String {
    let bytes = fragment.as_bytes();
    let mut decoded = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(hex) = fragment.get(i + 1..i + 3)
            && let Ok(value) = u8::from_str_radix(hex, 16)
        {
            decoded.push(value);
            i += 3;
        } else {
            decoded.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn relative_target(source: &str, path: &str) -> Option<String> {
    if path.is_empty() {
        return Some(source.into());
    }
    if path.starts_with('/') || path.split('/').next()?.contains(':') {
        return None;
    }
    let mut target = Path::new(source).parent()?.to_path_buf();
    for part in Path::new(path).components() {
        match part {
            std::path::Component::Normal(name) => target.push(name),
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir if target.pop() => {}
            _ => return None,
        }
    }
    Some(target.to_str()?.replace('\\', "/"))
}

fn anchors(root: &Path, pages: &BTreeSet<String>) -> Vec<Finding> {
    let targets: std::collections::BTreeMap<_, _> = pages
        .iter()
        .filter(|p| root.join(p).is_file())
        .map(|p| (p.as_str(), slugs(&read(root, p))))
        .collect();
    let mut findings = Vec::new();
    for &url in WEBSITE_DOC_URLS_AT_00F875C {
        let (page, fragment) = url.split_once('#').unwrap_or((url, ""));
        if !pages.contains(page) {
            continue;
        }
        let reason = match targets.get(page) {
            None => "file missing".to_owned(),
            Some(slugs) if !fragment.is_empty() && !slugs.contains(fragment) => {
                format!("has no #{fragment}")
            }
            _ => continue,
        };
        findings.push(finding(
            page,
            0,
            Check::Anchor,
            format!("{url} from the website: {reason}"),
        ));
    }
    let mut sources = BTreeSet::new();
    walk_markdown(root, root, &mut sources);
    for source in sources {
        let text = read(root, &source);
        for (n, link) in prose_links(&text) {
            let Some((path, fragment)) = link.split_once('#') else {
                continue;
            };
            let Some(page) = relative_target(&source, path) else {
                continue;
            };
            let fragment = decode(fragment);
            if pages.contains(&page)
                && !targets
                    .get(page.as_str())
                    .is_some_and(|s| s.contains(&fragment))
            {
                findings.push(finding(
                    &page,
                    n,
                    Check::Anchor,
                    format!("{source}:{n} links #{fragment}, which {page} does not have"),
                ));
            }
        }
    }
    findings
}

fn stub_headings(root: &Path, stubs: &[(&str, &[&str])]) -> Vec<Finding> {
    let mut findings = Vec::new();
    for &(page, required) in stubs {
        let text = if root.join(page).is_file() {
            read(root, page)
        } else {
            String::new()
        };
        let headings: BTreeSet<_> = markdown_lines(&text)
            .filter(|(_, lang, _)| lang.is_none())
            .filter_map(|(_, _, line)| heading(line))
            .collect();
        for &name in required {
            if !headings.contains(name) {
                findings.push(finding(
                    page,
                    0,
                    Check::Anchor,
                    format!("stub lost heading {name}"),
                ))
            }
        }
    }
    findings
}

fn paragraphs(text: &str) -> Vec<(usize, String)> {
    let mut result = Vec::new();
    let mut words = Vec::new();
    let mut start = 0;
    for (i, line) in text.lines().chain(std::iter::once("")).enumerate() {
        if line.trim().is_empty() {
            if !words.is_empty() {
                result.push((start, words.join(" ")));
                words.clear()
            }
        } else {
            if words.is_empty() {
                start = i + 1
            }
            words.extend(line.split_whitespace());
        }
    }
    result
}

fn alignment(readme: &str, npm: &str, root: &Path) -> Vec<Finding> {
    let mut findings = Vec::new();
    let mut taglines = Vec::new();
    let mut sentences = Vec::new();
    let guide = "docs/install.md";
    let guide_exists = root.join(guide).is_file();
    let guide_slugs = if guide_exists {
        slugs(&read(root, guide))
    } else {
        BTreeSet::new()
    };
    for (page, text, guide_url) in [
        ("README.md", readme, guide),
        (
            NPM,
            npm,
            "https://github.com/Langspan/LangSpan.dev/blob/main/docs/install.md",
        ),
    ] {
        let mut report =
            |n, reason: String| findings.push(finding(page, n, Check::Alignment, reason));
        if let Some(end) = text
            .lines()
            .position(|line| line.contains("</h1>") || line.starts_with("# "))
            && let Some((n, tag)) =
                paragraphs(&text.lines().skip(end + 1).collect::<Vec<_>>().join("\n"))
                    .into_iter()
                    .next()
        {
            taglines.push((end + 1 + n, tag));
        } else {
            report(1, "missing tagline after title".into())
        }
        if !(text.contains("macOS and Linux") || text.contains("macOS or Linux")) {
            report(1, "missing macOS and Linux platform statement".into());
        }
        let mut linked = false;
        for (n, url) in prose_links(text) {
            let (path, frag) = url.split_once('#').unwrap_or((&url, ""));
            if path == guide_url {
                linked = true;
                if !guide_exists || (!frag.is_empty() && !guide_slugs.contains(&decode(frag))) {
                    report(n, format!("broken install guide link {url}"))
                }
            }
        }
        if !linked {
            report(1, format!("missing link to {guide_url}"))
        }
        if let Some(sentence) = paragraphs(text).iter().find_map(|(n, p)| {
            p.split_inclusive(['.', '!', '?'])
                .find(|s| s.contains("`langspan` opens"))
                .map(|s| (*n, s.trim().to_owned()))
        }) {
            sentences.push(sentence)
        } else {
            report(
                1,
                "missing sentence describing what `langspan` opens".into(),
            )
        }
    }
    for (name, pair) in [
        ("tagline", taglines),
        ("bare `langspan` sentence", sentences),
    ] {
        if let [(n, left), (_, right)] = pair.as_slice()
            && left != right
        {
            findings.push(finding(
                "README.md",
                *n,
                Check::Alignment,
                format!("{name} differs: {left:?} vs {right:?}"),
            ));
        }
    }
    findings
}

fn ratchet(
    findings: &[Finding],
    in_scope: impl Fn(&str, Check) -> bool,
    list: &[(&str, &str)],
) -> Vec<String> {
    let mut errors = Vec::new();
    for f in findings {
        if !list.contains(&(f.page.as_str(), f.check.name())) {
            errors.push(format!("{f}: not on the not-yet-clean list"))
        }
    }
    for &(page, name) in list {
        if let Some(check) = [
            Check::Command,
            Check::Banned,
            Check::Anchor,
            Check::Alignment,
        ]
        .into_iter()
        .find(|c| c.name() == name)
            && in_scope(page, check)
            && !findings.iter().any(|f| f.page == page && f.check == check)
        {
            errors.push(format!("stale not-yet-clean entry ({page}, {name}): the page passes now, so remove the entry"));
        }
    }
    errors
}

const ROOT: &str = env!("CARGO_MANIFEST_DIR");
const NPM: &str = "packaging/npm/README.md";

fn read(root: &Path, page: &str) -> String {
    fs::read_to_string(root.join(page))
        .unwrap_or_else(|e| panic!("{page}: {e}"))
        .replace('\r', "")
}

fn walk_markdown(root: &Path, dir: &Path, pages: &mut BTreeSet<String>) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if entry.file_type().unwrap().is_dir() {
            if !entry.file_name().to_string_lossy().starts_with('.')
                && !matches!(entry.file_name().to_str(), Some("target" | "node_modules"))
            {
                walk_markdown(root, &path, pages);
            }
        } else if path.is_file() && path.extension().is_some_and(|ext| ext == "md") {
            pages.insert(
                path.strip_prefix(root)
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .replace('\\', "/"),
            );
        }
    }
}

fn page_set(root: &Path) -> BTreeSet<String> {
    let mut pages: BTreeSet<_> = [
        "README.md",
        NPM,
        "docs/README.md",
        "docs/usage.md",
        "docs/reference-overview.md",
        "docs/troubleshooting.md",
        "docs/roadmap.md",
        "docs/install.md",
        "docs/quickstart.md",
        "docs/common-tasks.md",
        "docs/wcp.md",
        "SECURITY.md",
    ]
    .into_iter()
    .filter(|p| root.join(p).is_file())
    .map(String::from)
    .collect();
    for dir in [
        "docs/usage",
        "docs/concepts",
        "docs/hosts",
        "docs/reference",
    ] {
        if root.join(dir).is_dir() {
            walk_markdown(root, &root.join(dir), &mut pages);
        }
    }
    pages.extend(STUBS.iter().map(|(page, _)| page.to_string()));
    pages
}

struct Runner {
    #[cfg(unix)]
    scratch: Scratch,
    #[cfg(unix)]
    env: Vec<(&'static str, std::ffi::OsString)>,
    #[cfg(unix)]
    results: std::collections::BTreeMap<Vec<String>, Option<String>>,
}

impl Runner {
    fn new(_name: &str) -> Self {
        #[cfg(unix)]
        {
            let scratch = Scratch::new(_name);
            let dir = &scratch.0;
            option_table::prepare("status", dir);
            let bin = dir.join("bin");
            fs::create_dir(&bin).unwrap();
            for name in ["gh", "npm"] {
                super::support::write_prewarmed_executable(
                    bin.join(name),
                    format!(
                        "#!/bin/sh\necho \"$0 $*\" >> '{}/stub-calls.log'\nexit 1\n",
                        dir.display()
                    ),
                );
            }
            let mut path = bin.into_os_string();
            path.push(":");
            path.push(super::support::path_without_agents());
            let ceiling = dir
                .parent()
                .unwrap()
                .canonicalize()
                .unwrap()
                .into_os_string();
            Self {
                scratch,
                results: Default::default(),
                env: vec![
                    ("PATH", path),
                    ("GIT_CEILING_DIRECTORIES", ceiling),
                    ("GIT_CONFIG_NOSYSTEM", "1".into()),
                    ("GIT_CONFIG_GLOBAL", "/dev/null".into()),
                    ("GIT_ALLOW_PROTOCOL", "file".into()),
                    ("GIT_TERMINAL_PROMPT", "0".into()),
                ],
            }
        }
        #[cfg(not(unix))]
        Self {}
    }

    #[cfg(unix)]
    fn refusal(&mut self, words: &[String]) -> Option<String> {
        let dir = &self.scratch.0;
        let fill = |word: &str| {
            if word.is_empty() || word.contains(char::is_whitespace) {
                word.replace("ROOT/", &format!("{}/", dir.join("root").display()))
            } else {
                option_table::command_line(word, None, dir).remove(0)
            }
        };
        let args = if words.iter().all(|w| {
            !w.is_empty()
                && !w.contains(char::is_whitespace)
                && !(w.starts_with("--") && w.contains('='))
        }) {
            option_table::command_line(&words.join(" "), None, dir)
        } else {
            words
                .iter()
                .map(|word| match word.split_once('=') {
                    Some((flag, value)) if flag.starts_with("--") => {
                        format!("{flag}={}", fill(value))
                    }
                    _ => fill(word),
                })
                .collect()
        };
        let home = dir.join("owner");
        let args: Vec<_> = args
            .into_iter()
            .map(|arg| arg.replace("$HOME", &home.to_string_lossy()))
            .collect();
        if let Some(result) = self.results.get(&args) {
            return result.clone();
        }
        let output = super::run_with(dir, &dir.join("state"), &args, &self.env);
        let result = match output {
            Some(output) => output_refusal(&output),
            None => Some("ran past 30 s".into()),
        };
        self.results.insert(args, result.clone());
        result
    }

    fn commands(&mut self, page: &str, text: &str) -> Vec<Finding> {
        let mut findings = Vec::new();
        for (line, command) in command_lines(text) {
            let mut report = |reason: String| {
                findings.push(Finding {
                    page: page.into(),
                    line,
                    check: Check::Command,
                    detail: format!("`{command}`: {reason}"),
                })
            };
            match variants(&command) {
                Err(reason) => report(reason),
                Ok(forms) => {
                    for form in forms {
                        if let Some(reason) = static_check(&form) {
                            report(reason);
                        }
                        #[cfg(unix)]
                        if !denied(&form.words)
                            && let Some(reason) = self.refusal(&form.words)
                        {
                            report(reason);
                        }
                    }
                }
            }
        }
        findings
    }
}

#[cfg(unix)]
fn stub_calls(scratch: &Scratch) -> Vec<String> {
    match fs::read_to_string(scratch.0.join("stub-calls.log")) {
        Ok(log) => log.lines().map(String::from).collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => panic!("reading stub calls: {e}"),
    }
}

fn readme(page: &str) -> bool {
    matches!(page, "README.md" | NPM | "docs/README.md")
}
fn usage_or_reference(page: &str) -> bool {
    matches!(page, "docs/usage.md" | "docs/reference-overview.md")
        || page.starts_with("docs/usage/")
        || page.starts_with("docs/reference/")
}

fn assert_clean(errors: Vec<String>) {
    assert!(
        errors.is_empty(),
        "{}\nThe not-yet-clean list can only shrink. Remove each entry when its page passes and delete the list when empty.\nFix the page, or (only for a page that already failed) keep its not-yet-clean entry.",
        errors.join("\n")
    );
}

fn command_group(name: &str, includes: impl Fn(&str) -> bool) {
    let root = Path::new(ROOT);
    let pages: BTreeSet<_> = page_set(root).into_iter().filter(|p| includes(p)).collect();
    let mut runner = Runner::new(name);
    let findings: Vec<_> = pages
        .iter()
        .flat_map(|p| runner.commands(p, &read(root, p)))
        .collect();
    let errors = ratchet(
        &findings,
        |p, c| pages.contains(p) && c == Check::Command,
        NOT_YET_CLEAN,
    );
    #[cfg(unix)]
    let errors = errors
        .into_iter()
        .chain(
            stub_calls(&runner.scratch)
                .into_iter()
                .map(|call| format!("stub gh/npm called: {call}")),
        )
        .collect();
    assert_clean(errors);
}

#[test]
fn docs_commands_on_the_readme_pages_parse() {
    command_group("readmes", readme);
}
#[test]
fn docs_commands_on_the_usage_and_reference_pages_parse() {
    command_group("usage-docs", usage_or_reference);
}
#[test]
fn docs_commands_on_the_other_pages_parse() {
    command_group("other", |p| !readme(p) && !usage_or_reference(p));
}

#[test]
fn docs_banned_forms_anchors_and_readme_alignment() {
    let root = Path::new(ROOT);
    let pages = page_set(root);
    let mut findings = anchors(root, &pages);
    findings.extend(stub_headings(root, STUBS));
    for p in &pages {
        findings.extend(banned(p, &read(root, p)));
    }
    findings.extend(alignment(&read(root, "README.md"), &read(root, NPM), root));
    assert_clean(ratchet(
        &findings,
        |p, c| pages.contains(p) && c != Check::Command,
        NOT_YET_CLEAN,
    ));
}

#[test]
fn docs_not_yet_clean_list_is_well_formed() {
    let pages = page_set(Path::new(ROOT));
    for &(page, name) in NOT_YET_CLEAN {
        assert!(pages.contains(page), "unknown page {page}");
        assert!(
            [
                Check::Command,
                Check::Anchor,
                Check::Alignment,
                Check::Banned
            ]
            .iter()
            .any(|c| c.name() == name),
            "unknown check {name}"
        );
    }
    for pair in NOT_YET_CLEAN.windows(2) {
        assert!(pair[0] < pair[1], "duplicate or unsorted entries: {pair:?}");
    }
}

fn expect_finding(findings: &[Finding], page: &str, line: usize, check: Check, detail: &str) {
    assert!(
        findings.iter().any(|f| f.page == page
            && f.line == line
            && f.check == check
            && f.detail.contains(detail)),
        "expected {page}:{line} [{}] mentioning {detail:?}, got {findings:?}",
        check.name()
    );
}

fn form(words: &[&str]) -> Variant {
    Variant {
        words: words.iter().map(|w| w.to_string()).collect(),
        synopsis_flags: vec![],
    }
}

#[test]
fn docs_land_rejects_an_unknown_option() {
    let findings =
        Runner::new("land-doc").commands("example.md", "\n```sh\nlangspan land --bogus\n```");
    expect_finding(&findings, "example.md", 3, Check::Command, "unknown option");
    assert!(denied(&form(&["land", "--bogus"]).words));
}

#[test]
fn docs_path_invocations_are_checked() {
    let findings = Runner::new("path-doc").commands(
        "example.md",
        "```sh\n./target/release/langspan land --bogus\n./target/release/langspan status --json\n```",
    );
    expect_finding(
        &findings,
        "example.md",
        2,
        Check::Command,
        "`langspan land --bogus`: unknown option",
    );
    assert_eq!(findings.len(), 1, "{findings:?}");
}

#[test]
fn docs_gemini_retirement_context() {
    let text = "## Gemini CLI\n\nThe adapter was\nretired.\n\nUse Gemini CLI.\n\nGemini CLI support is no\nlonger available.";
    let findings = banned("hosts.md", text);
    expect_finding(&findings, "hosts.md", 6, Check::Banned, "Gemini CLI");
    assert_eq!(findings.len(), 1, "{findings:?}");
}

#[test]
fn docs_brief_requires_a_request_id() {
    let brief = form(&["brief", "s1"]);
    assert!(!denied(&brief.words));
    #[cfg(unix)]
    {
        let refusal = Runner::new("brief-doc").refusal(&brief.words);
        assert!(
            refusal.is_some_and(|r| r.contains("--request-id")),
            "expected a binary refusal naming --request-id"
        );
    }
    assert_eq!(
        static_check(&brief).as_deref(),
        Some("mutation without --request-id")
    );
}

#[test]
fn docs_status_doctor_and_commit_have_no_parse_findings() {
    #[cfg(unix)]
    let mut runner = Runner::new("valid-doc");
    for words in [&["status", "--json"][..], &["doctor"]] {
        let command = form(words);
        assert_eq!(static_check(&command), None);
        assert!(!denied(&command.words));
        #[cfg(unix)]
        assert_eq!(runner.refusal(&command.words), None);
    }
    let commit = form(&["commit", "--mine", "-m", "msg"]);
    assert_eq!(static_check(&commit), None);
    assert!(!denied(&commit.words));
    #[cfg(unix)]
    assert_eq!(runner.refusal(&commit.words), None);
}

#[cfg(unix)]
#[test]
fn docs_an_option_valid_only_elsewhere_is_drift() {
    let mut runner = Runner::new("misplaced-option");
    let home = runner.refusal(&form(&["status", "--home", "foo"]).words);
    let apply = runner.refusal(&form(&["status", "--apply"]).words);
    assert!(
        home.as_deref()
            .is_some_and(|m| m.starts_with("--home is valid only for "))
            && apply
                .as_deref()
                .is_some_and(|m| m.starts_with("--apply is valid only for ")),
        "expected both binary refusals, got {home:?} and {apply:?}"
    );
}

#[cfg(unix)]
#[test]
fn docs_misplaced_home_is_a_command_finding() {
    let findings = Runner::new("misplaced-home")
        .commands("example.md", "```sh\nlangspan status --home foo\n```");
    expect_finding(
        &findings,
        "example.md",
        2,
        Check::Command,
        "--home is valid only for ",
    );
}

#[cfg(unix)]
#[test]
fn docs_commit_with_a_flag_it_does_not_take_is_drift() {
    let findings = Runner::new("commit-doc").commands(
        "example.md",
        "```sh\nlangspan commit --mine --hosts claude-code -m x\n```",
    );
    expect_finding(
        &findings,
        "example.md",
        2,
        Check::Command,
        "option --hosts is not valid for this command",
    );
}

#[cfg(unix)]
#[test]
fn docs_parse_errors_and_runtime_errors_are_distinct() {
    for (message, rejected) in [
        ("--message needs a value", true),
        ("duplicate option --mine", true),
        ("unknown refusal: coordination unavailable: offline", true),
        ("--limit must be an integer", true),
        (
            "a commit message is required: use -m MESSAGE or --message MESSAGE for each paragraph",
            true,
        ),
        (
            "cannot read --units unknown option: No such file or directory",
            false,
        ),
        (
            "could not replay the event log: no coordination store",
            false,
        ),
    ] {
        let stderr = serde_json::json!({"level": "error", "message": message}).to_string();
        assert_eq!(
            parse_refusal(&stderr).as_deref(),
            rejected.then_some(message)
        );
    }
}

#[cfg(unix)]
#[test]
fn docs_unsuccessful_exits_require_a_known_explanation() {
    use std::os::unix::process::ExitStatusExt;
    let report = "FIX missing hook\n1 thing(s) need attention.\n";
    let offline = r#"{"level":"error","message":"coordination unavailable: offline"}"#;
    let unknown = r#"{"level":"error","message":"unexpected refusal"}"#;
    for (status, stdout, stderr, drift) in [
        (0, "", unknown, false),
        (1 << 8, report, "", false),
        (1 << 8, report, unknown, true),
        (1 << 8, "partial output", "", true),
        (2 << 8, report, "", true),
        (2 << 8, "", offline, false),
        (2 << 8, "", unknown, true),
        (2 << 8, "", "unstructured failure", true),
        (9, report, offline, true),
    ] {
        let output = std::process::Output {
            status: std::process::ExitStatus::from_raw(status),
            stdout: stdout.into(),
            stderr: stderr.into(),
        };
        assert_eq!(output_refusal(&output).is_some(), drift, "{output:?}");
    }
}

#[test]
fn docs_external_paths_stay_static() {
    for (path, external) in [
        ("/outside", true),
        ("--root=/outside", true),
        ("--home=~someone", true),
        ("ROOT/file", false),
        ("--root=STATE", false),
        ("HOME2", false),
        ("$HOME/file", false),
        ("~/file", false),
        ("ROOT/../../outside", true),
    ] {
        let forms = variants(&format!("langspan doctor {path}")).unwrap();
        assert_eq!(denied(&forms[0].words), external, "{path}");
    }
}

#[test]
fn docs_wake_requires_a_request_id() {
    let wake = form(&["wake", "enable", "ws1", "--host", "claude-code"]);
    assert_eq!(
        static_check(&wake).as_deref(),
        Some("mutation without --request-id")
    );
    assert!(denied(&wake.words));
}

#[test]
fn docs_synopsis_flags_are_checked() {
    let mut runner = Runner::new("synopsis");
    let findings = runner.commands(
        "usage.md",
        "```sh\nlangspan check flaky WORKSPACE [--name NAME] [--json]\n```",
    );
    assert!(findings.is_empty(), "{findings:?}");
    let findings = runner.commands(
        "usage.md",
        "```sh\nlangspan check flaky WORKSPACE [--frob]\n```",
    );
    expect_finding(
        &findings,
        "usage.md",
        2,
        Check::Command,
        "unknown option --frob",
    );
}

#[test]
fn docs_ratchet_reports_unlisted_findings_and_stale_entries() {
    let findings = [Finding {
        page: "a.md".into(),
        line: 4,
        check: Check::Banned,
        detail: "trunk".into(),
    }];
    let all = |_: &str, _: Check| true;
    let errors = ratchet(&findings, all, &[]);
    assert_eq!(
        errors,
        ["a.md:4 [banned] trunk: not on the not-yet-clean list"]
    );
    assert!(ratchet(&findings, all, &[("a.md", "banned")]).is_empty());
    assert_eq!(
        ratchet(&findings, all, &[("a.md", "banned"), ("b.md", "banned")]),
        ["stale not-yet-clean entry (b.md, banned): the page passes now, so remove the entry"]
    );
}

#[test]
fn docs_npm_readme_reports_refused_commands() {
    let findings = Runner::new("npm-doc").commands(NPM, "```shell\nlangspan setup --frob\n```");
    expect_finding(&findings, NPM, 2, Check::Command, "unknown option --frob");
    assert!(denied(&form(&["setup", "--frob"]).words));
}

#[test]
fn docs_setup_checks_options_statically() {
    let valid = form(&["setup", "--interactive"]);
    assert_eq!(static_check(&valid), None);
    assert_eq!(
        static_check(&form(&["setup", "--frob"])).as_deref(),
        Some("unknown option --frob")
    );
    assert!(denied(&valid.words));
}

#[test]
fn docs_continuations_keep_the_first_line_number() {
    let lines = command_lines(
        r#"```sh
$ langspan status \
    --mine \
    --json
```"#,
    );
    assert_eq!(lines.len(), 1, "expected one joined command");
    assert_eq!(lines[0].0, 2);
    assert_eq!(
        lines[0].1.split_whitespace().collect::<Vec<_>>(),
        ["langspan", "status", "--mine", "--json"]
    );
}

#[test]
fn docs_anchor_links_resolve_punctuation_in_headings() {
    let scratch = Scratch::new("anchors");
    let root = &scratch.0;
    fs::create_dir(root.join("docs")).unwrap();
    fs::write(
        root.join("docs/install.md"),
        "## Take over an ended session's uncommitted work\n",
    )
    .unwrap();
    fs::write(root.join("docs/links.md"),"[missing](install.md#no-such-heading)\n[valid](install.md#take-over-an-ended-sessions-uncommitted-work)\n").unwrap();
    let findings = anchors(root, &BTreeSet::from(["docs/install.md".into()]));
    assert_eq!(
        findings.len(),
        1,
        "expected exactly one missing anchor: {findings:?}"
    );
    expect_finding(
        &findings,
        "docs/install.md",
        1,
        Check::Anchor,
        "docs/links.md:1 links #no-such-heading, which docs/install.md does not have",
    );
}

#[test]
fn docs_live_dashboard_url_is_a_stub_for_the_one_tui() {
    let root = Path::new(ROOT);
    let page = "docs/usage/the-live-dashboard.md";
    let text = read(root, page);
    let map = read(root, "docs/feature-map.json");
    for gone in [
        "src/cli/setup/guide.rs",
        "src/cli/setup/hermes_guide.rs",
        "src/cli/setup/live_offer.rs",
    ] {
        assert!(!map.contains(gone), "{gone} is deleted");
        assert!(!root.join(gone).exists(), "{gone} still exists");
    }
    let nonempty = text.lines().filter(|line| !line.trim().is_empty()).count();
    assert!(
        nonempty <= 24,
        "{page} has {nonempty} nonempty lines; the website URL should be a short stub"
    );
    assert!(
        text.contains("? for shortcuts") && text.contains("`/swarm <goal>`"),
        "{page} must name the one TUI"
    );
    let anchors = slugs(&text);
    assert!(anchors.contains("watch-from-a-terminal"), "{anchors:?}");
    assert!(anchors.contains("replay"), "{anchors:?}");
}

fn slice_between<'a>(text: &'a str, start: &str, end: &str) -> &'a str {
    let at = text
        .find(start)
        .unwrap_or_else(|| panic!("missing {start}"));
    let rest = &text[at..];
    match rest.find(end) {
        Some(stop) if stop > 0 => &rest[..stop],
        _ => rest,
    }
}

fn feature_slice<'a>(map: &'a str, id: &str) -> &'a str {
    let key = format!("\"id\": \"{id}\"");
    let at = map.find(&key).unwrap_or_else(|| panic!("missing {id}"));
    let rest = &map[at + key.len()..];
    let end = rest.find("\n          \"id\":").unwrap_or(rest.len());
    &map[at..at + key.len() + end]
}

#[test]
fn docs_swarm_steps_follow_the_shipped_flow() {
    let root = Path::new(ROOT);
    let readme = read(root, "README.md");
    let quick = read(root, "docs/quickstart.md");
    let connect = slice_between(&quick, "## 2. Connect your agent", "## 3. Start a swarm");
    let start = slice_between(&quick, "## 3. Start a swarm", "## 4. See a refused edit");
    let guide = read(root, "docs/usage/start-a-swarm.md");
    let swarm = slice_between(
        &guide,
        "## Start from your checkout",
        "### Grok Build members",
    );
    let setup = read(root, "docs/usage/set-up-in-one-command.md");
    let readme_start = slice_between(&readme, "## Start a swarm", "## Hosts");
    assert!(readme_start.contains("a lead agent plus up to three others"));
    for section in [readme_start, connect, &setup] {
        let goal = section.find("Start a swarm on").expect("goal question");
        let hosts = section
            .find("Found Claude Code and Codex")
            .expect("detected hosts");
        let choice = section.find("Yes, both").expect("connect choice");
        assert!(
            goal < hosts && hosts < choice,
            "goal question, then detected hosts, then Yes, both"
        );
    }
    assert!(connect.contains("langspan setup repository"));
    for gone in ["More actions", "Review repository policy", "Open LangSpan"] {
        assert!(!connect.contains(gone), "quickstart still says {gone}");
    }
    let common = read(root, "docs/common-tasks.md");
    let common_start = slice_between(&common, "## Start a swarm", "## Return to or stop a swarm");
    for section in [readme_start, start, swarm, common_start] {
        let (_, launched) = section.split_once("/swarm ").expect("start with a goal");
        assert!(
            launched.contains("langspan swarm attach"),
            "attach after launch"
        );
    }
    for page in [&readme, &quick, &guide, &common] {
        assert!(!page.contains("Space to pick") && !page.contains("Space to switch"));
    }
    for section in [readme_start, start] {
        assert!(section.contains("/swarm Fix the failing parser test"));
    }
    for page in [readme_start, &quick] {
        assert!(page.find("Yes, both").unwrap() < page.find("/swarm ").unwrap());
    }
    let flat = swarm.split_whitespace().collect::<Vec<_>>().join(" ");
    let (_, picker) = flat
        .split_once("`langspan swarm view` still opens")
        .expect("compatibility scope");
    assert!(picker.contains("Space switches its host"));
}

#[test]
fn docs_bold_ui_labels_in_the_walkthroughs_exist_in_source() {
    let root = Path::new(ROOT);
    let renderers = [
        read(root, "src/tui/shell.rs"),
        read(root, "src/cli/swarm_control/start.rs"),
        read(root, "src/cli/swarm_control/swarm.rs"),
    ];
    for (page, start, end) in [
        ("README.md", "## Start a swarm", "## Hosts"),
        (
            "docs/usage/start-a-swarm.md",
            "## Restart a member",
            "## Return to a swarm",
        ),
        (
            "docs/usage/the-live-dashboard.md",
            "# The live dashboard",
            "## Watch from a terminal",
        ),
        (
            "docs/quickstart.md",
            "## 2. Connect your agent",
            "## Optional example",
        ),
        ("docs/common-tasks.md", "## Start a swarm", "## Commit only"),
        (
            "docs/usage/set-up-in-one-command.md",
            "### Use TUI onboarding",
            "## Run setup",
        ),
        (
            "docs/usage/start-a-swarm.md",
            "## Start from your checkout",
            "### Grok Build members",
        ),
    ] {
        let markdown = read(root, page);
        for label in slice_between(&markdown, start, end)
            .split("**")
            .skip(1)
            .step_by(2)
        {
            assert!(
                renderers.iter().any(|source| source.contains(label)),
                "{page}: unknown UI label {label:?}"
            );
        }
    }
}

#[test]
fn docs_swarm_controls_and_workspace_have_distinct_guides() {
    let root = Path::new(ROOT);
    let page = read(root, "docs/usage/the-live-dashboard.md");
    let watch = slice_between(&page, "## Watch from a terminal", "## Swarm control pane");
    let controls = slice_between(&page, "## Swarm control pane", "## Replay");
    assert!(watch.contains("one TUI"), "{watch}");
    assert!(!watch.contains("swarm view"), "{watch}");
    for retired in [
        "Overview",
        "Agents `4`",
        "Lanes `5`",
        "Workspaces `6`",
        "Activity `7`",
        "Swarm `9`",
        "`/` filters",
        "command palette",
    ] {
        assert!(!page.contains(retired), "guide still advertises {retired}");
    }
    for control in [
        "`langspan swarm view [SWARM]`",
        "Enter to focus",
        "`w` to focus",
        "`M` to write",
        "`E` to end",
        "`X` to stop",
        "`n` to pick hosts",
        "`?` for keys",
        "`p` to pause",
        "`y` to copy",
        "`Y` to copy",
    ] {
        assert!(
            controls.contains(control),
            "missing swarm control {control}"
        );
    }
    let map = read(root, "docs/feature-map.json");
    let workspace = feature_slice(&map, "workspace");
    assert!(workspace.contains("docs/usage/the-live-dashboard.md#watch-from-a-terminal"));
    assert!(!workspace.contains("#swarm-control-pane"));
    let swarm = feature_slice(&map, "start-a-swarm");
    assert!(swarm.contains("docs/usage/the-live-dashboard.md#swarm-control-pane"));
    assert!(!swarm.contains("#watch-from-a-terminal"));

    let guide = read(root, "docs/feature-map.md");
    for (id, title) in [
        ("live-terminal", "Live terminal"),
        ("lanes", "Lanes"),
        ("inspector", "Inspector"),
        ("command-palette", "Command palette"),
    ] {
        assert!(
            !map.contains(&format!("\"id\": \"{id}\"")),
            "{id} is retired"
        );
        assert!(
            !guide.lines().any(|line| line == format!("### {title}")),
            "{title} is retired"
        );
    }
    for catalog in [&map, &guide] {
        assert!(!catalog.contains("#compatibility-pane"));
    }
    let rendered = slice_between(&guide, "### Start a swarm", "### Task ledger");
    assert!(rendered.contains("#swarm-control-pane"));
    assert!(!rendered.contains("#watch-from-a-terminal"));
}

#[test]
fn docs_stub_keeps_its_pinned_heading() {
    let scratch = Scratch::new("stub-page");
    let root = &scratch.0;
    let page = "docs/old.md";
    let list: &[(&str, &[&str])] = &[(page, &["Current availability"])];
    fs::create_dir(root.join("docs")).unwrap();
    fs::write(root.join(page), "# Old page\n").unwrap();
    let findings = stub_headings(root, list);
    assert!(
        findings.iter().any(|f| f.page == page
            && f.check == Check::Anchor
            && f.detail.contains("stub lost heading Current availability")),
        "expected a finding for the missing stub heading, got {findings:?}"
    );
    fs::write(root.join(page), "# Old page\n\n## Current availability\n").unwrap();
    assert!(stub_headings(root, list).is_empty());
}

#[test]
fn docs_banned_wording_and_its_exceptions() {
    let page = "a.md";
    let findings = banned(page, "Build from trunk.");
    expect_finding(&findings, page, 1, Check::Banned, "trunk");
    let scope = |p: &str, c: Check| p == page && c == Check::Banned;
    let errors = ratchet(&findings, scope, &[]);
    assert!(
        errors
            .iter()
            .any(|e| e.contains("a.md:1 [banned]") && e.contains("not on the not-yet-clean list")),
        "{errors:?}"
    );
    assert!(ratchet(&findings, scope, &[(page, "banned")]).is_empty());
    assert!(banned(page, "trunk-red").is_empty());
    expect_finding(
        &banned(page, "On main, run this."),
        page,
        1,
        Check::Banned,
        "On main",
    );
    assert!(banned(page, "the badge for checks on main").is_empty());
}

#[test]
fn docs_readme_taglines_must_match() {
    let scratch = Scratch::new("align");
    let root = &scratch.0;
    fs::create_dir(root.join("docs")).unwrap();
    fs::write(root.join("docs/install.md"), "# Install\n").unwrap();
    let readme = "<h1>LangSpan</h1>\n\nCoordinate edits.\n\nRuns on macOS and Linux.\n\n[Install](docs/install.md)\n\n`langspan` opens setup.\n";
    let npm = "# langspan\n\nShare changes.\n\nRuns on macOS and Linux.\n\n[Install](https://github.com/Langspan/LangSpan.dev/blob/main/docs/install.md)\n\n`langspan` opens setup.\n";
    let findings = alignment(readme, npm, root);
    assert!(
        findings.iter().any(|f| f.page == "README.md"
            && f.check == Check::Alignment
            && f.detail.contains("Coordinate edits.")
            && f.detail.contains("Share changes.")),
        "expected a README finding naming both taglines, got {findings:?}"
    );
}

#[cfg(unix)]
#[test]
fn docs_stub_gh_records_a_call() {
    let runner = Runner::new("stub-gh");
    let dir = &runner.scratch.0;
    let mut cmd = std::process::Command::new(dir.join("bin/gh"));
    super::support::in_home(&mut cmd, &dir.join("owner"))
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_STATE_DIR", dir.join("state"))
        .envs(runner.env.iter().map(|(k, v)| (*k, v)))
        .current_dir(dir)
        .arg("--version")
        .output()
        .unwrap();
    assert!(
        stub_calls(&runner.scratch)
            .iter()
            .any(|call| call.ends_with("/bin/gh --version"))
    );
}

#[test]
fn docs_pipe_ends_the_command() {
    let forms = variants("langspan status --json | jq .").unwrap();
    let words: Vec<_> = forms.iter().map(|v| &v.words).collect();
    assert_eq!(
        words,
        [&["status", "--json"]],
        "expected the command before the pipe"
    );
}

#[test]
fn headless_reference_documents_the_stream_and_its_bounded_form() {
    let reference = include_str!("../../docs/reference/cli.md");
    for term in [
        "watch --ndjson",
        "--max-lines",
        "status --json",
        "summary",
        "--width",
    ] {
        assert!(reference.contains(term), "CLI reference lacks {term}");
    }
}

#[test]
fn troubleshooting_quotes_setup_and_install_errors() {
    let scratch = Scratch::new("setup-errors");
    let home = scratch.0.join("owner");
    let home = home.to_str().unwrap();
    let guide = include_str!("../../docs/troubleshooting.md");
    for args in [
        vec!["setup", "--yes", "--home", home],
        vec!["install", "--hosts", "hermes", "--apply", "--home", home],
    ] {
        let args = args.into_iter().map(String::from).collect::<Vec<_>>();
        let output = super::run(&scratch.0, &scratch.0.join("state"), &args);
        assert!(!output.status.success());
        let error: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
        let message = error["message"]
            .as_str()
            .unwrap()
            .replace(home, "~")
            .replace('\\', "/");
        assert!(guide.contains(&format!("`{message}`")), "{message}");
    }
}

#[test]
fn docs_headless_swarm_commands_and_host_registration() {
    let root = Path::new(ROOT);
    let guide = read(root, "docs/usage/start-a-swarm.md");
    let section = slice_between(&guide, "## Headless swarms", "## Related documents");
    for term in [
        "langspan swarm start --headless --lead",
        "langspan swarm join --session",
        "CLAUDE_CODE_SESSION_ATTENDED=0",
        "langspan session start",
        "--headless",
        "Claude Code",
        "Codex",
        "Cursor",
        "Antigravity",
        "Grok Build",
        "Hermes",
    ] {
        assert!(
            section.contains(term),
            "docs/usage/start-a-swarm.md Headless swarms section lacks {term}"
        );
    }
    let reference = read(root, "docs/reference/cli.md");
    for term in [
        "langspan swarm start --headless --lead SESSION",
        "langspan swarm join --session SESSION --request-id ID",
        "langspan session start ID WORKSPACE [--headless]",
    ] {
        assert!(
            reference.contains(term),
            "docs/reference/cli.md lacks {term}"
        );
    }
    let map = read(root, "docs/feature-map.json");
    let swarm = feature_slice(&map, "start-a-swarm");
    for term in [
        "langspan swarm start --headless --lead SESSION",
        "langspan swarm join --session SESSION --request-id ID",
        "docs/usage/start-a-swarm.md#headless-swarms",
        "tests/cli_transcript/headless_swarm.rs",
    ] {
        assert!(
            swarm.contains(term),
            "docs/feature-map.json start-a-swarm lacks {term}"
        );
    }
    let help = super::help();
    for term in [
        "swarm start --headless --lead SESSION",
        "swarm join --session SESSION --request-id ID",
        "session start ID WORKSPACE [--headless]",
    ] {
        assert!(help.contains(term), "langspan --help lacks {term}");
    }
}
