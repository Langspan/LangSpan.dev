use crate::lex::{PLAIN, strip};
use crate::py::{self, read_text};
use crate::ratchets::Counts;
use crate::ws::walk;
use crate::{re, re_at};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub const FIX: &str = "Wait on the real signal with support::wait_for(...) for 5 s or more, or mark a deliberate short wait with `// INVARIANT: why`";
pub const PROGRAM_FIX: &str = "A busy machine holds up any program's start for 10 s and more, so such a test fails with nothing wrong. Check the time the product records, or step a clock; to see that a program ends at all, use `wait_with_output`: nextest ends a test that hangs";
const NEXTEST: &str = ".config/nextest.toml";
const DIRS: [&str; 3] = [
    "tests",
    "tools/gate-checks/tests",
    "tools/release-smoke/tests",
];
const FIXED_SLEEP_NS: u128 = 200_000_000;
const SHORT_NS: u128 = 5_000_000_000;
const PROGRAM_NS: u128 = 30_000_000_000;

#[derive(Default)]
struct Found {
    fixed: BTreeSet<usize>,
    short: BTreeSet<usize>,
    long: BTreeSet<usize>,
    program: BTreeSet<usize>,
    endless: BTreeSet<usize>,
}

fn nanos(unit: &str, digits: &str) -> u128 {
    let per = match unit {
        "secs" => 1_000_000_000,
        "millis" => 1_000_000,
        "micros" => 1_000,
        _ => 1,
    };
    let value: u128 = digits.replace('_', "").parse().unwrap_or(u128::MAX);
    value.saturating_mul(per)
}

fn durations(text: &str) -> Vec<(usize, usize, u128)> {
    py::finds(
        re!(r"(?:std::time::)?Duration::from_(secs|millis|micros|nanos)\(\s*([0-9_]+)\s*\)"),
        text,
        0,
    )
    .iter()
    .filter_map(|c| {
        let whole = c.get(0)?;
        Some((whole.start(), whole.end(), nanos(&c[1], &c[2])))
    })
    .collect()
}

fn call_args(code: &str, open: usize) -> Vec<(usize, usize)> {
    let (mut depth, mut start, mut args) = (0i64, open + 1, Vec::new());
    for (at, byte) in code.bytes().enumerate().skip(open) {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b',' if depth == 1 => {
                args.push((start, at));
                start = at + 1;
            }
            _ => {}
        }
        if depth == 0 {
            args.push((start, at));
            break;
        }
    }
    args
}

fn waited(code: &str, mut at: usize) -> bool {
    let mut depth = 0i64;
    let mut wrapped = false;
    while let Some(open) = code[..at].rfind(['(', '[', '{', ')', ']', '}']) {
        at = open;
        match code.as_bytes()[open] {
            b')' | b']' | b'}' => depth += 1,
            _ if depth > 0 => depth -= 1,
            b'{' => return wrapped,
            b'[' => {}
            _ => match re!(r"(\w+!?)\s*\z").find(&code[..open]).map(|m| m.as_str()) {
                Some("Some" | "Ok") => wrapped = true,
                Some(name) => {
                    return !name.trim_end().ends_with('!')
                        && !matches!(name.trim_end(), "advance" | "checked_sub");
                }
                None => {}
            },
        }
    }
    wrapped
}

fn scan(raw: &str, kill_ns: u128) -> Found {
    let code = strip(raw, PLAIN);
    let raw_lines = py::splitlines(raw);
    let line_at = |at: usize| py::count_nl(&code, at) + 1;
    let explained = |line: usize| {
        [line, line - 1].into_iter().any(|line| {
            line > 0
                && raw_lines
                    .get(line - 1)
                    .is_some_and(|text| re!(r"(?://|/\*)[^\n]*\bINVARIANT:\s*\S").is_match(text))
        })
    };
    let mut found = Found::default();
    for (at, text) in raw_lines.iter().enumerate() {
        let waits = re!(r"(?:\b|\\n)(?:while|until)\b.*\bdo\b.*\bsleep\s+[0-9]").is_match(text);
        if waits && !re!(r"-lt\b|\bkill -0\b").is_match(text) && !explained(at + 1) {
            found.endless.insert(at + 1);
        }
    }

    for call in py::finds(re!(r"(\bfn\s+|\.)?\bsleep\s*\("), &code, 0) {
        let Some(whole) = call.get(0) else { continue };
        let before = call.get(1).map_or("", |m| m.as_str());
        if before.starts_with("fn") {
            continue;
        }
        let line = line_at(whole.end());
        let arg = call_args(&code, whole.end() - 1)
            .first()
            .and_then(|&(start, end)| code.get(start..end))
            .map_or("", str::trim);
        if !matches!(durations(arg)[..], [(0, end, ns)] if end == arg.len() && ns < FIXED_SLEEP_NS)
        {
            found.fixed.insert(line);
        } else if before.is_empty() && !explained(line) {
            found.short.insert(line);
        }
    }

    for call in py::finds(
        re!(r"(\bfn\s+)?\b(wait_\w+|poll_\w+|recv_timeout|with_timeout|timeout|settles)\s*\("),
        &code,
        0,
    ) {
        let Some(whole) = call.get(0) else { continue };
        if call.get(1).is_some() {
            continue;
        }
        let args = call_args(&code, whole.end() - 1);
        let ends = args
            .iter()
            .any(|&(start, end)| code[start..end].contains("try_wait("));
        for (index, (start, end)) in args.into_iter().enumerate() {
            let arg = &code[start..end];
            if (&call[2] == "settles" && index != 2)
                || re_at!(r"\s*(?:async\s+)?(?:move\s+)?\|").is_match(arg)
            {
                continue;
            }
            for (at, _, ns) in durations(arg) {
                let line = line_at(start + at);
                if ends && ns < PROGRAM_NS {
                    found.program.insert(line);
                }
                if ns < SHORT_NS && !explained(line) && !explained(line_at(whole.end())) {
                    found.short.insert(line);
                }
            }
        }
    }

    for (start, _, ns) in durations(&code) {
        let from = code[..start].rfind([';', '{', '}']).map_or(0, |at| at + 1);
        let (before, line) = (&code[from..start], line_at(start));
        let timed = re!(r"\bassert!\([\s\S]*(?:\belapsed(?:\(\))?|\btook)\s*<=?\s*(?:\w+::)*\z");
        if ns < PROGRAM_NS && timed.is_match(before) {
            found.program.insert(line);
        }
        if explained(line_at(from + before.len() - before.trim_start().len())) || explained(line) {
            continue;
        }
        let ceiling = re!(
            r"\blet\s+(?:mut\s+)?(?:\w+\s*(?::[^=]+)?=\s*(?:std::time::)?Instant::now\(\)|\w*(?:deadline|until)\w*\s*(?::[^=]+)?=.*)\s*\+\s*\z|\bwhile\b.*\.elapsed\(\)\s*<=?\s*\z"
        );
        if ns < SHORT_NS && ceiling.is_match(before) {
            found.short.insert(line);
        }
        let limit = re!(
            r"(?i)\b(?:const|static|let)\s+(?:mut\s+)?\w*(?:hang|timeout|deadline|limit|budget|bound|until)\w*\b|(?:timeout|deadline|limit|budget|bound)\w*\s*:\s*\z"
        );
        let past = re!(r"-\s*\z|\bUNIX_EPOCH\s*\+\s*\z").is_match(before);
        if ns >= kill_ns && !past && (limit.is_match(before) || waited(&code, start)) {
            found.long.insert(line);
        }
    }
    found
}

fn shortest_kill(root: &str) -> Result<u128, String> {
    let path = py::join(root, NEXTEST);
    let text = read_text(&path)?;
    let mut shortest = None;
    for (number, line) in text.lines().enumerate() {
        if line.trim_start().starts_with('#') || !line.contains("slow-timeout") {
            continue;
        }
        let kill = re!(r#"^slow-timeout = \{ period = "(\d+)s", terminate-after = (\d+) \}$"#)
            .captures(line)
            .map(|c| nanos("secs", &c[1]).saturating_mul(nanos("nanos", &c[2])))
            .ok_or_else(|| {
                format!(
                    "{NEXTEST}:{}: write it as `slow-timeout = {{ period = \"60s\", terminate-after = 3 }}`, so the longest wait a test may ask for is known",
                    number + 1
                )
            })?;
        shortest = Some(shortest.unwrap_or(kill).min(kill));
    }
    shortest.ok_or_else(|| format!("{NEXTEST}: no slow-timeout, so a hung test never ends"))
}

fn scan_all(root: &str) -> Result<BTreeMap<String, Found>, String> {
    let kill_ns = shortest_kill(root)?;
    let mut files = Vec::new();
    for dir in DIRS {
        walk(Path::new(root), dir, &|_, _| false, &mut files);
    }
    let mut out = BTreeMap::new();
    for path in files.into_iter().filter(|path| path.ends_with(".rs")) {
        let mut found = scan(&read_text(&py::join(root, &path))?, kill_ns);
        if path.starts_with("tests/support/") {
            found.short.clear();
            found.endless.clear();
        }
        out.insert(path, found);
    }
    Ok(out)
}

pub fn count(root: &str, counts: &mut Counts) -> Result<Vec<String>, String> {
    let mut refused = Vec::new();
    for (path, found) in scan_all(root)? {
        counts.add(
            "wait",
            "tests",
            &path,
            &found.short.into_iter().collect::<Vec<_>>(),
        );
        counts.add(
            "program-time",
            "tests",
            &path,
            &found.program.into_iter().collect::<Vec<_>>(),
        );
        refused.extend(found.fixed.iter().map(|line| format!(
            "{path}:{line}: a fixed sleep of 200 ms or more; wait on the condition with tests/support/waits.rs"
        )));
        refused.extend(found.endless.iter().map(|line| format!(
            "{path}:{line}: a shell loop that nothing ends; it outlives a test that fails: use support::until_there(...), or say in an `// INVARIANT:` note what ends it"
        )));
        refused.extend(found.long.iter().map(|line| format!(
            "{path}:{line}: a limit no shorter than the time after which nextest kills the test; lower it, or say in an `// INVARIANT:` note why it is never reached"
        )));
    }
    Ok(refused)
}
