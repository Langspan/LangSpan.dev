use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const WEEK_S: i64 = 7 * 24 * 3600;
const MAX_REPORT_BYTES: u64 = 64 * 1024 * 1024;
const GIT_TIMEOUT: Duration = Duration::from_secs(120);
const REVERTS: &str = "This reverts commit ";
const FIXES_LANDED: &str = "Fixes-landed:";
const MAIN_RED: &str = "main-red";
const TRUNK_RED: &str = "trunk-red";

struct Inputs {
    root: PathBuf,
    rev: String,
    since_s: i64,
    until_s: i64,
    runs: Option<PathBuf>,
    junit: Option<PathBuf>,
    issues: Option<PathBuf>,
}

struct Landed {
    sha: String,
    stamp: i64,
    message: String,
}

#[derive(Serialize)]
struct Revert {
    commit: String,
    reverted: String,
    within_7d: bool,
}

#[derive(Serialize)]
struct Fixup {
    commit: String,
    fixed: String,
    within_7d: bool,
}

#[derive(Serialize)]
struct Flaky {
    report: String,
    test: String,
}

#[derive(Serialize)]
struct Rerun {
    run: Value,
    sha: Value,
    passed_on_attempt: u64,
}

#[derive(Serialize, Clone)]
struct Red {
    number: Value,
    state: Value,
}

#[derive(Serialize)]
struct Ledger {
    since: String,
    until: String,
    landed: usize,
    reverts: Vec<Revert>,
    reverts_within_7d: usize,
    revert_rate: Option<f64>,
    fixups: Vec<Fixup>,
    fixups_within_7d: usize,
    junit_reports: usize,
    flaky: Vec<Flaky>,
    infra_reruns: Vec<Rerun>,
    main_red: Vec<Red>,
    trunk_red: Vec<Red>,
}

#[derive(Debug, PartialEq)]
struct TestCase {
    classname: Option<String>,
    name: Option<String>,
    children: Vec<String>,
}

pub(super) fn command(
    options: &mut BTreeMap<String, String>,
    json: bool,
    now_s: i64,
) -> Result<String, crate::Error> {
    let since = options.remove("--since").ok_or(
        "`report ledger` needs --since TIME, the start of the window, such as 2026-12-09T00:00:00Z",
    )?;
    let since_s = parse_instant(&since)?;
    let until_s = match options.remove("--until") {
        Some(until) => parse_instant(&until)?,
        None => now_s,
    };
    let root = match options.remove("--root") {
        Some(root) => PathBuf::from(root),
        None => std::env::current_dir()?,
    };
    let inputs = Inputs {
        root,
        rev: options
            .remove("--rev")
            .unwrap_or_else(|| "origin/main".to_owned()),
        since_s,
        until_s,
        runs: options.remove("--runs").map(PathBuf::from),
        junit: options.remove("--junit").map(PathBuf::from),
        issues: options.remove("--issues").map(PathBuf::from),
    };
    let out = options.remove("--out").map(PathBuf::from);
    crate::cli::options::no_unused_options(options)?;
    let data = ledger(&inputs)
        .map_err(|error| format!("report ledger: cannot read the inputs: {error}"))?;
    if let Some(out) = out {
        std::fs::write(&out, serde_json::to_string_pretty(&data)? + "\n")
            .map_err(|error| format!("report ledger: cannot write {}: {error}", out.display()))?;
    }
    if json {
        Ok(serde_json::to_string(&data)? + "\n")
    } else {
        Ok(markdown(&data))
    }
}

fn digits(text: &str, width: usize) -> Option<(i64, &str)> {
    let head = text.get(..width)?;
    if !head.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some((head.parse().ok()?, text.get(width..)?))
}

pub(super) fn civil(text: &str) -> Option<(i64, i64, i64, &str)> {
    let (year, rest) = digits(text, 4)?;
    let (month, rest) = digits(rest.strip_prefix('-')?, 2)?;
    let (day, rest) = digits(rest.strip_prefix('-')?, 2)?;
    let days_in_month = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => return None,
    };
    (1..=days_in_month)
        .contains(&day)
        .then_some((year, month, day, rest))
}

pub(super) fn instant(text: &str) -> Option<i64> {
    let (year, month, day, rest) = civil(text)?;
    let (hour, rest) = digits(rest.strip_prefix('T')?, 2)?;
    let (minute, rest) = digits(rest.strip_prefix(':')?, 2)?;
    let (second, mut rest) = digits(rest.strip_prefix(':')?, 2)?;
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    if let Some(fraction) = rest.strip_prefix('.') {
        rest = fraction.trim_start_matches(|character: char| character.is_ascii_digit());
        if rest.len() == fraction.len() {
            return None;
        }
    }
    let offset_s = if matches!(rest, "Z" | "z") {
        0
    } else {
        let (sign, zone) = match rest.strip_prefix('+') {
            Some(zone) => (1, zone),
            None => (-1, rest.strip_prefix('-')?),
        };
        let (hours, zone) = digits(zone, 2)?;
        let (minutes, zone) = digits(zone.strip_prefix(':')?, 2)?;
        if !zone.is_empty() || hours > 23 || minutes > 59 {
            return None;
        }
        sign * (hours * 3600 + minutes * 60)
    };
    let days = crate::time::clock::days_from_civil(year, month, day);
    Some(days * 86_400 + hour * 3600 + minute * 60 + second - offset_s)
}

fn parse_instant(text: &str) -> Result<i64, crate::Error> {
    instant(text).ok_or_else(|| {
        format!("{text:?} is not an ISO 8601 time with a zone, such as 2026-12-09T00:00:00Z").into()
    })
}

fn format_instant(at_s: i64) -> String {
    let (days, rest) = (at_s.div_euclid(86_400), at_s.rem_euclid(86_400));
    let (year, month, day) = crate::time::clock::civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}+00:00",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

fn git(root: &Path, args: &[&str]) -> Result<String, crate::Error> {
    let limit = usize::try_from(MAX_REPORT_BYTES)?;
    let bytes = crate::git::output(root, args, Instant::now() + GIT_TIMEOUT, limit)?;
    Ok(String::from_utf8(bytes)?)
}

fn commits(
    root: &Path,
    rev: &str,
    since_s: i64,
    until_s: i64,
) -> Result<Vec<Landed>, crate::Error> {
    let raw = git(
        root,
        &[
            "log",
            "--first-parent",
            "--format=%H%x00%ct%x00%B%x01",
            &format!("--since={}", format_instant(since_s)),
            &format!("--until={}", format_instant(until_s)),
            rev,
            "--",
        ],
    )?;
    let mut landed = Vec::new();
    for record in raw.split('\x01') {
        let record = record.trim_matches('\n');
        if record.is_empty() {
            continue;
        }
        let mut parts = record.splitn(3, '\0');
        let (Some(sha), Some(stamp), Some(message)) = (parts.next(), parts.next(), parts.next())
        else {
            return Err(format!("git log gave an unexpected record: {record:?}").into());
        };
        landed.push(Landed {
            sha: sha.to_owned(),
            stamp: stamp.parse()?,
            message: message.to_owned(),
        });
    }
    Ok(landed)
}

fn committed_at(root: &Path, sha: &str) -> Option<i64> {
    git(root, &["show", "-s", "--format=%ct", sha, "--"])
        .ok()?
        .trim()
        .parse()
        .ok()
}

fn hex_run(text: &str) -> usize {
    text.bytes()
        .take_while(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        .count()
}

fn reverted_shas(message: &str) -> Vec<&str> {
    message
        .split(REVERTS)
        .skip(1)
        .filter_map(|rest| rest.get(..hex_run(rest).min(40)))
        .filter(|sha| sha.len() >= 7)
        .collect()
}

fn fixed_shas(message: &str) -> Vec<&str> {
    message
        .split('\n')
        .filter_map(|line| line.strip_prefix(FIXES_LANDED))
        .map(|rest| rest.trim_matches([' ', '\t']))
        .filter(|sha| (7..=40).contains(&sha.len()) && hex_run(sha) == sha.len())
        .collect()
}

fn follow_ups<T>(
    landed: &[Landed],
    targets: fn(&str) -> Vec<&str>,
    stamp_of: &dyn Fn(&str) -> Option<i64>,
    row: fn(String, String, bool) -> T,
) -> Vec<T> {
    let mut rows = Vec::new();
    for commit in landed {
        for target in targets(&commit.message) {
            let within =
                stamp_of(target).is_some_and(|then| (0..=WEEK_S).contains(&(commit.stamp - then)));
            rows.push(row(commit.sha.clone(), target.to_owned(), within));
        }
    }
    rows
}

fn unescape(text: &str) -> Result<String, crate::Error> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('&') {
        out.push_str(before);
        let (entity, after) = after
            .split_once(';')
            .ok_or_else(|| format!("an unterminated entity in {text:?}"))?;
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => entity
                .strip_prefix("#x")
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .or_else(|| {
                    entity
                        .strip_prefix('#')
                        .and_then(|decimal| decimal.parse().ok())
                })
                .and_then(char::from_u32),
        };
        out.push(decoded.ok_or_else(|| format!("an unknown entity &{entity};"))?);
        rest = after;
    }
    out.push_str(rest);
    Ok(out)
}

fn attributes(text: &str) -> Result<Vec<(String, String)>, crate::Error> {
    let mut found = Vec::new();
    let mut rest = text.trim_start();
    while !rest.is_empty() {
        let (name, after) = rest
            .split_once('=')
            .ok_or_else(|| format!("an attribute without a value in <{text}>"))?;
        let after = after.trim_start();
        let (quote, value) = match (after.strip_prefix('"'), after.strip_prefix('\'')) {
            (Some(value), _) => ('"', value),
            (None, Some(value)) => ('\'', value),
            (None, None) => return Err(format!("an unquoted attribute in <{text}>").into()),
        };
        let (value, after) = value
            .split_once(quote)
            .ok_or_else(|| format!("an unterminated attribute in <{text}>"))?;
        found.push((name.trim().to_owned(), unescape(value)?));
        rest = after.trim_start();
    }
    Ok(found)
}

fn split_tag(text: &str) -> Option<(&str, &str)> {
    let mut quote = None;
    for (at, character) in text.char_indices() {
        match (quote, character) {
            (None, '"' | '\'') => quote = Some(character),
            (Some(open), _) if open == character => quote = None,
            (None, '>') => return Some((text.get(..at)?, text.get(at + 1..)?)),
            _ => {}
        }
    }
    None
}

const SKIPPED: [(&str, &str); 4] = [("?", "?>"), ("!--", "-->"), ("![CDATA[", "]]>"), ("!", ">")];

fn test_cases(xml: &str) -> Result<Vec<TestCase>, crate::Error> {
    let mut cases: Vec<TestCase> = Vec::new();
    let mut stack: Vec<(String, Option<usize>)> = Vec::new();
    let mut rest = xml;
    let mut seen_root = false;
    'tags: while let Some((_, tail)) = rest.split_once('<') {
        for (start, end) in SKIPPED {
            if let Some(inner) = tail.strip_prefix(start) {
                rest = inner
                    .split_once(end)
                    .ok_or_else(|| format!("an unterminated <{start}"))?
                    .1;
                continue 'tags;
            }
        }
        let (body, after) = split_tag(tail).ok_or("an unterminated tag")?;
        rest = after;
        if let Some(name) = body.strip_prefix('/') {
            let name = name.trim();
            match stack.pop() {
                Some((open, _)) if open == name => continue,
                Some((open, _)) => return Err(format!("</{name}> closes <{open}>").into()),
                None => return Err(format!("</{name}> closes nothing").into()),
            }
        }
        let (body, empty) = match body.strip_suffix('/') {
            Some(body) => (body, true),
            None => (body, false),
        };
        let (name, attribute_text) = body.split_once(char::is_whitespace).unwrap_or((body, ""));
        if name.is_empty() {
            return Err("a tag without a name".into());
        }
        if stack.is_empty() {
            if seen_root {
                return Err(format!("<{name}> follows the root element").into());
            }
            seen_root = true;
        }
        if let Some(case) = stack
            .last()
            .and_then(|(_, index)| *index)
            .and_then(|index| cases.get_mut(index))
        {
            case.children.push(name.to_owned());
        }
        let found = attributes(attribute_text)?;
        let mut index = None;
        if name == "testcase" {
            let value = |key: &str| {
                found
                    .iter()
                    .find(|(name, _)| name == key)
                    .map(|(_, value)| value.clone())
            };
            cases.push(TestCase {
                classname: value("classname"),
                name: value("name"),
                children: Vec::new(),
            });
            index = Some(cases.len() - 1);
        }
        if !empty {
            stack.push((name.to_owned(), index));
        }
    }
    if let Some((open, _)) = stack.last() {
        return Err(format!("<{open}> is never closed").into());
    }
    if !seen_root {
        return Err("no root element".into());
    }
    Ok(cases)
}

fn xml_files(directory: &Path, found: &mut Vec<PathBuf>) -> Result<(), crate::Error> {
    let mut entries = std::fs::read_dir(directory)
        .map_err(|error| format!("{}: {error}", directory.display()))?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<Vec<_>, _>>()?;
    entries.sort();
    let (directories, files): (Vec<_>, Vec<_>) =
        entries.into_iter().partition(|path| path.is_dir());
    found.extend(
        files
            .into_iter()
            .filter(|path| path.extension().is_some_and(|extension| extension == "xml")),
    );
    for directory in directories {
        xml_files(&directory, found)?;
    }
    Ok(())
}

fn flaky(directory: &Path) -> Result<(usize, Vec<Flaky>), crate::Error> {
    let mut paths = Vec::new();
    xml_files(directory, &mut paths)?;
    let mut found = Vec::new();
    for path in &paths {
        if std::fs::metadata(path)?.len() > MAX_REPORT_BYTES {
            return Err(format!(
                "{} is over the {MAX_REPORT_BYTES}-byte bound",
                path.display()
            )
            .into());
        }
        let text = std::fs::read_to_string(path)?;
        let cases = test_cases(&text).map_err(|error| format!("{}: {error}", path.display()))?;
        let report = path
            .strip_prefix(directory)
            .unwrap_or(path)
            .to_string_lossy()
            .into_owned();
        for case in cases {
            let has = |child: &str| case.children.iter().any(|name| name == child);
            if has("flakyFailure") && !has("failure") {
                found.push(Flaky {
                    report: report.clone(),
                    test: format!(
                        "{} {}",
                        case.classname.as_deref().unwrap_or("None"),
                        case.name.as_deref().unwrap_or("None")
                    ),
                });
            }
        }
    }
    Ok((paths.len(), found))
}

fn field(value: &Value, name: &str) -> Result<Value, crate::Error> {
    value
        .get(name)
        .cloned()
        .ok_or_else(|| format!("an entry has no {name:?}: {value}").into())
}

fn instant_of(value: &Value, name: &str) -> Result<i64, crate::Error> {
    let text = value
        .get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{name:?} is missing or not a string: {value}"))?;
    parse_instant(text)
}

fn infra_reruns(pages: &Value, since_s: i64, until_s: i64) -> Result<Vec<Rerun>, crate::Error> {
    let mut rows = Vec::new();
    for page in pages
        .as_array()
        .ok_or("the runs file is not a list of pages")?
    {
        if !page.is_object() {
            return Err(format!("a runs page is not an object: {page}").into());
        }
        let Some(runs) = page.get("workflow_runs") else {
            continue;
        };
        for run in runs.as_array().ok_or("workflow_runs is not a list")? {
            let created = instant_of(run, "created_at")?;
            let attempt = run.get("run_attempt").and_then(Value::as_u64).unwrap_or(1);
            let success = run.get("conclusion").and_then(Value::as_str) == Some("success");
            if (since_s..until_s).contains(&created) && attempt > 1 && success {
                rows.push(Rerun {
                    run: field(run, "id")?,
                    sha: field(run, "head_sha")?,
                    passed_on_attempt: attempt,
                });
            }
        }
    }
    Ok(rows)
}

fn red_issues(
    issues: &Value,
    since_s: i64,
    until_s: i64,
) -> Result<(Vec<Red>, Vec<Red>), crate::Error> {
    let (mut main_red, mut trunk_red) = (Vec::new(), Vec::new());
    for issue in issues.as_array().ok_or("the issues file is not a list")? {
        if !(since_s..until_s).contains(&instant_of(issue, "createdAt")?) {
            continue;
        }
        let row = Red {
            number: field(issue, "number")?,
            state: issue.get("state").cloned().unwrap_or(Value::Null),
        };
        let labels: Option<Vec<&str>> =
            issue.get("labels").and_then(Value::as_array).map(|labels| {
                labels
                    .iter()
                    .filter_map(|label| label.get("name").and_then(Value::as_str))
                    .collect()
            });
        match labels {
            None => main_red.push(row),
            Some(labels) => {
                if labels.contains(&MAIN_RED) {
                    main_red.push(row.clone());
                }
                if labels.contains(&TRUNK_RED) {
                    trunk_red.push(row);
                }
            }
        }
    }
    Ok((main_red, trunk_red))
}

fn read_json(path: &Path) -> Result<Value, crate::Error> {
    let file = std::fs::File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    if file.metadata()?.len() > MAX_REPORT_BYTES {
        return Err(format!(
            "{} is over the {MAX_REPORT_BYTES}-byte bound",
            path.display()
        )
        .into());
    }
    serde_json::from_reader(std::io::BufReader::new(file))
        .map_err(|error| format!("{}: {error}", path.display()).into())
}

fn ledger(inputs: &Inputs) -> Result<Ledger, crate::Error> {
    let landed = commits(&inputs.root, &inputs.rev, inputs.since_s, inputs.until_s)?;
    let stamp_of = |sha: &str| committed_at(&inputs.root, sha);
    let reverts = follow_ups(
        &landed,
        reverted_shas,
        &stamp_of,
        |commit, reverted, within_7d| Revert {
            commit,
            reverted,
            within_7d,
        },
    );
    let fixups = follow_ups(
        &landed,
        fixed_shas,
        &stamp_of,
        |commit, fixed, within_7d| Fixup {
            commit,
            fixed,
            within_7d,
        },
    );
    let (junit_reports, flaky) = match &inputs.junit {
        Some(directory) => flaky(directory)?,
        None => (0, Vec::new()),
    };
    let infra_reruns = match &inputs.runs {
        Some(path) => infra_reruns(&read_json(path)?, inputs.since_s, inputs.until_s)?,
        None => Vec::new(),
    };
    let (main_red, trunk_red) = match &inputs.issues {
        Some(path) => red_issues(&read_json(path)?, inputs.since_s, inputs.until_s)?,
        None => (Vec::new(), Vec::new()),
    };
    let reverts_within_7d = reverts.iter().filter(|row| row.within_7d).count();
    let revert_rate = (!landed.is_empty()).then(|| {
        let rate = reverts_within_7d as f64 / landed.len() as f64;
        (rate * 10_000.0).round() / 10_000.0
    });
    Ok(Ledger {
        since: format_instant(inputs.since_s),
        until: format_instant(inputs.until_s),
        landed: landed.len(),
        reverts_within_7d,
        reverts,
        revert_rate,
        fixups_within_7d: fixups.iter().filter(|row| row.within_7d).count(),
        fixups,
        junit_reports,
        flaky,
        infra_reruns,
        main_red,
        trunk_red,
    })
}

fn short(sha: &str) -> String {
    sha.chars().take(10).collect()
}

fn late(within_7d: bool) -> &'static str {
    if within_7d {
        ""
    } else {
        " (landed over 7 days earlier, or unknown)"
    }
}

fn markdown(data: &Ledger) -> String {
    let rate = data
        .revert_rate
        .map_or_else(|| "n/a".to_owned(), |rate| format!("{:.2}%", rate * 100.0));
    let mut lines = vec![
        format!(
            "### Revert and flake ledger, {} to {}",
            data.since, data.until
        ),
        String::new(),
        "| landed | reverts within 7 days | revert rate | owner fix-ups within 7 days | flaky retries | JUnit reports | infra reruns | main-red opened | trunk-red opened |".to_owned(),
        "| --- | --- | --- | --- | --- | --- | --- | --- | --- |".to_owned(),
        format!(
            "| {} | {} | {rate} | {} | {} | {} | {} | {} | {} |",
            data.landed,
            data.reverts_within_7d,
            data.fixups_within_7d,
            data.flaky.len(),
            data.junit_reports,
            data.infra_reruns.len(),
            data.main_red.len(),
            data.trunk_red.len(),
        ),
    ];
    for row in &data.reverts {
        lines.push(format!(
            "- revert `{}` of `{}`{}",
            short(&row.commit),
            short(&row.reverted),
            late(row.within_7d)
        ));
    }
    for row in &data.fixups {
        lines.push(format!(
            "- fix-up `{}` of `{}`{}",
            short(&row.commit),
            short(&row.fixed),
            late(row.within_7d)
        ));
    }
    for row in &data.flaky {
        lines.push(format!("- flaky: `{}` ({})", row.test, row.report));
    }
    for row in &data.infra_reruns {
        lines.push(format!(
            "- infra: run {} passed on attempt {}",
            row.run, row.passed_on_attempt
        ));
    }
    lines.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn main_red_and_trunk_red_issues_are_counted_apart_by_label() {
        let since = parse_instant("2026-12-09T00:00:00Z").unwrap();
        let until = parse_instant("2026-12-10T00:00:00Z").unwrap();
        let issues = json!([
            {"number": 1, "state": "OPEN", "createdAt": "2026-12-09T01:00:00Z", "labels": [{"name": "main-red"}]},
            {"number": 2, "state": "CLOSED", "createdAt": "2026-12-09T02:00:00Z", "labels": [{"name": "trunk-red"}]},
            {"number": 3, "state": "OPEN", "createdAt": "2026-12-09T03:00:00Z", "labels": [{"name": "main-red"}, {"name": "trunk-red"}]},
            {"number": 4, "state": "OPEN", "createdAt": "2026-12-09T04:00:00Z", "labels": [{"name": "bug"}]},
            {"number": 5, "state": "OPEN", "createdAt": "2026-12-10T00:00:00Z", "labels": [{"name": "main-red"}]},
            {"number": 6, "createdAt": "2026-12-09T05:00:00Z"},
        ]);
        let (main_red, trunk_red) = red_issues(&issues, since, until).unwrap();
        let numbers =
            |rows: &[Red]| -> Vec<Value> { rows.iter().map(|row| row.number.clone()).collect() };
        assert_eq!(numbers(&main_red), [json!(1), json!(3), json!(6)]);
        assert_eq!(numbers(&trunk_red), [json!(2), json!(3)]);
        assert_eq!(main_red.last().map(|row| &row.state), Some(&Value::Null));
        assert!(red_issues(&json!([{"number": 1}]), since, until).is_err());
        assert!(
            red_issues(
                &json!([{"createdAt": "2026-12-09T05:00:00Z"}]),
                since,
                until
            )
            .is_err()
        );
    }

    #[test]
    fn infra_reruns_need_a_later_passing_attempt_inside_the_window() {
        let since = parse_instant("2026-12-09T00:00:00Z").unwrap();
        let until = parse_instant("2026-12-10T00:00:00Z").unwrap();
        let pages = json!([{}, {"workflow_runs": [
            {"id": 7, "head_sha": "a", "run_attempt": 2, "conclusion": "success", "created_at": "2026-12-09T04:00:00Z"},
            {"id": 8, "head_sha": "b", "run_attempt": 2, "conclusion": "success", "created_at": "2026-12-10T00:00:00Z"},
            {"id": 9, "head_sha": "c", "conclusion": "success", "created_at": "2026-12-09T04:00:00Z"},
        ]}]);
        let rows = infra_reruns(&pages, since, until).unwrap();
        assert_eq!(
            serde_json::to_value(&rows).unwrap(),
            json!([{"run": 7, "sha": "a", "passed_on_attempt": 2}])
        );
        assert!(infra_reruns(&json!(["x"]), since, until).is_err());
        assert!(infra_reruns(&json!([{"workflow_runs": [{"id": 1}]}]), since, until).is_err());
    }

    #[test]
    fn the_junit_scanner_reads_only_direct_children_and_refuses_broken_xml() {
        let cases = test_cases(
            "<?xml version=\"1.0\"?>\n<!-- nextest -->\n<testsuites><testsuite>\
             <testcase classname=\"a&amp;b\" name='x &gt; y'><system-out><![CDATA[<failure/>]]></system-out>\
             <flakyFailure message=\"a > b\"><stackTrace/></flakyFailure></testcase>\
             <testcase name=\"n&#x41;&#66;\"><rerunFailure/></testcase></testsuite></testsuites>",
        )
        .unwrap();
        assert_eq!(
            cases,
            [
                TestCase {
                    classname: Some("a&b".into()),
                    name: Some("x > y".into()),
                    children: vec!["system-out".into(), "flakyFailure".into()],
                },
                TestCase {
                    classname: None,
                    name: Some("nAB".into()),
                    children: vec!["rerunFailure".into()],
                },
            ]
        );
        for broken in [
            "",
            "<a>",
            "<a></b>",
            "</a>",
            "<a/><b/>",
            "<a x=1/>",
            "<a x=\"&nope;\"/>",
            "<a x=\"&amp\"/>",
            "<a x=\"1/>",
            "<a",
            "<!-- open",
        ] {
            assert!(test_cases(broken).is_err(), "{broken:?}");
        }
    }

    #[test]
    fn trailers_and_revert_lines_name_hex_commits_only() {
        let sha = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(
            reverted_shas(&format!(
                "This reverts commit {sha}.\nThis reverts commit abc12."
            )),
            [sha]
        );
        assert_eq!(
            reverted_shas(&format!("This reverts commit {sha}ff")),
            [sha]
        );
        assert_eq!(
            fixed_shas(&format!(
                "Fixes-landed:\t{sha} \nFixes-landed: {sha}x\n Fixes-landed: {sha}\nFixes-landed: abcdef1\nFixes-landed: ABCDEF1"
            )),
            [sha, "abcdef1"]
        );
    }

    #[test]
    fn times_need_a_zone_and_print_in_utc() {
        let at = parse_instant("2026-12-09T00:00:00Z").unwrap();
        assert_eq!(parse_instant("2026-12-09T02:00:00+02:00").unwrap(), at);
        assert_eq!(parse_instant("2026-12-08T19:00:00.25-05:00").unwrap(), at);
        assert_eq!(format_instant(at), "2026-12-09T00:00:00+00:00");
        assert_eq!(
            parse_instant("2024-02-29T00:00:00Z")
                .map(format_instant)
                .unwrap(),
            "2024-02-29T00:00:00+00:00"
        );
        for bad in [
            "2026-12-09",
            "2026-12-09T00:00:00",
            "2026-02-30T00:00:00Z",
            "2026-12-09T24:00:00Z",
            "2026-12-09T00:00:00+0200",
            "2026-12-09T00:00:00.Z",
            "2026-12-09T00:00:00Zjunk",
            "yesterday",
        ] {
            assert!(parse_instant(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_markdown_marks_late_follow_ups_and_an_empty_rate() {
        let data = Ledger {
            since: "s".into(),
            until: "u".into(),
            landed: 0,
            reverts: vec![Revert {
                commit: "c".repeat(40),
                reverted: "r".repeat(40),
                within_7d: false,
            }],
            reverts_within_7d: 0,
            revert_rate: None,
            fixups: vec![Fixup {
                commit: "f".repeat(40),
                fixed: "abcdef1".into(),
                within_7d: true,
            }],
            fixups_within_7d: 1,
            junit_reports: 0,
            flaky: vec![],
            infra_reruns: vec![],
            main_red: vec![],
            trunk_red: vec![Red {
                number: json!(9),
                state: json!("OPEN"),
            }],
        };
        let text = markdown(&data);
        assert!(
            text.contains("| 0 | 0 | n/a | 1 | 0 | 0 | 0 | 0 | 1 |"),
            "{text}"
        );
        assert!(
            text.contains(
                "- revert `cccccccccc` of `rrrrrrrrrr` (landed over 7 days earlier, or unknown)"
            ),
            "{text}"
        );
        assert!(
            text.contains("- fix-up `ffffffffff` of `abcdef1`\n"),
            "{text}"
        );
    }
}
