use super::args::{Parsed, python_int};
use super::{Failure, MAX_LIST_BYTES, PLATFORMS, Refused, checked, fixed1, fsum, read_bounded};
use serde_json::Value;

const SINGLE_SECONDS: f64 = 2.0;
const REST: &str = "*";
const DRY_RUN_BINARY: &str = "langspan::benchmark_harness";
const DRY_RUN_PREFIX: &str = "dry_run_";
const MAX_TIMES_BYTES: u64 = 1 << 20;
const MAX_JUNIT_BYTES: u64 = 32 << 20;
const HEADER: &str = "\
# Measured test time per CI platform, read by `gate-checks ci-shards`
# (tools/gate-checks/src/hosted/ci_shards.rs) to balance the full lane's
# shards. Columns: platform, nextest binary id, test name (* for the
# binary's other tests), seconds, tests. Rewrite a platform's rows from
# full runs' JUnit reports, dry runs on (a test in several runs gets its
# mean):
#   bash scripts/gate-checks.sh ci-shards record --platform linux run-*/junit-linux-*/junit.xml
";

type Rows = Vec<(String, (f64, i64))>;
type Binaries = Vec<(String, Rows)>;
type Runs = Vec<(String, Vec<(String, Vec<f64>)>)>;

fn slot<'a, V: Default>(list: &'a mut Vec<(String, V)>, key: &str) -> &'a mut V {
    let at = match list.iter().position(|(k, _)| k == key) {
        Some(at) => at,
        None => {
            list.push((key.to_string(), V::default()));
            list.len() - 1
        }
    };
    &mut list[at].1
}

fn get<'a, V>(list: &'a [(String, V)], key: &str) -> Option<&'a V> {
    list.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

fn python_float(text: &str) -> Option<f64> {
    let text = crate::py::strip(text);
    let bytes = text.as_bytes();
    let underscores_ok = bytes.iter().enumerate().all(|(i, b)| {
        *b != b'_'
            || (i > 0
                && bytes[i - 1].is_ascii_digit()
                && bytes.get(i + 1).is_some_and(u8::is_ascii_digit))
    });
    if underscores_ok {
        text.replace('_', "").parse().ok()
    } else {
        None
    }
}

fn read_times(path: &str, platform: Option<&str>) -> Result<[Binaries; 2], Failure> {
    let mut times: [Binaries; 2] = [Vec::new(), Vec::new()];
    if platform.is_none() && !std::path::Path::new(path).exists() {
        return Ok(times);
    }
    let bytes = read_bounded(path, MAX_TIMES_BYTES)?;
    let text = String::from_utf8(bytes)
        .map_err(|e| Failure::Crashed(crate::py::decode_error(e.as_bytes(), &e.utf8_error())))?;
    for (index, line) in crate::py::splitlines(&text).into_iter().enumerate() {
        let number = index + 1;
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        let row = match fields.as_slice() {
            [_, _, _, seconds, tests] => python_float(seconds).zip(python_int(tests)),
            _ => None,
        };
        let Some(row) = row else {
            return Err(Refused(format!(
                "{path}:{number}: expected platform, binary, test, seconds and tests separated by tabs"
            ))
            .into());
        };
        let Some(on) = PLATFORMS.iter().position(|p| *p == fields[0]) else {
            return Err(Refused(format!(
                "{path}:{number}: unknown platform {}; expected one of {}",
                crate::py::repr(fields[0]),
                PLATFORMS.join(", ")
            ))
            .into());
        };
        *slot(slot(&mut times[on], fields[1]), fields[2]) = row;
    }
    if let Some(platform) = platform {
        let on = PLATFORMS.iter().position(|p| *p == platform).unwrap_or(0);
        if times[on].is_empty() {
            return Err(Refused(format!(
                "{path} has no {platform} times; record them from a full run's JUnit reports (see its header)"
            ))
            .into());
        }
    }
    Ok(times)
}

fn platform_times(path: &str, platform: &str) -> Result<Binaries, Failure> {
    let on = PLATFORMS.iter().position(|p| *p == platform).unwrap_or(0);
    let [linux, macos] = read_times(path, Some(platform))?;
    Ok(if on == 0 { linux } else { macos })
}

fn is_tag(node: &roxmltree::Node, tag: &str) -> bool {
    node.is_element() && node.tag_name().namespace().is_none() && node.tag_name().name() == tag
}

pub fn record(args: &Parsed) -> Result<(), Failure> {
    let mut times = read_times(&args.times, None)?;
    let mut seen: Runs = Vec::new();
    for path in &args.junit {
        let bytes = read_bounded(path, MAX_JUNIT_BYTES)?;
        let text =
            String::from_utf8(bytes).map_err(|e| Failure::Crashed(format!("{path}: {e}")))?;
        let options = roxmltree::ParsingOptions {
            allow_dtd: true,
            ..roxmltree::ParsingOptions::default()
        };
        let doc = roxmltree::Document::parse_with_options(&text, options)
            .map_err(|e| Failure::Crashed(format!("{path}: {e}")))?;
        for suite in doc.descendants().filter(|n| is_tag(n, "testsuite")) {
            let binary = checked(suite.attribute("name").unwrap_or(""), "binary id")?;
            for case in suite.descendants().filter(|n| is_tag(n, "testcase")) {
                let test = checked(case.attribute("name").unwrap_or(""), "test name")?;
                let raw = case.attribute("time").unwrap_or("0");
                let time = python_float(raw).ok_or_else(|| {
                    Failure::Crashed(format!(
                        "could not convert string to float: {}",
                        crate::py::repr(raw)
                    ))
                })?;
                slot(slot(&mut seen, binary), test).push(time);
            }
        }
    }
    if seen.is_empty() {
        return Err(Refused("the JUnit reports hold no tests".into()).into());
    }
    let mut binaries: Binaries = Vec::new();
    for (binary, tests) in &seen {
        let rows = slot(&mut binaries, binary);
        for (test, runs) in tests {
            let seconds = fsum(runs.iter().copied()) / runs.len() as f64;
            let rounded: f64 = format!("{seconds:.3}").parse().unwrap_or(seconds);
            if rounded >= SINGLE_SECONDS {
                *slot(rows, test) = (seconds, 1);
            } else {
                let rest = slot(rows, REST);
                *rest = (rest.0 + seconds, rest.1 + 1);
            }
        }
    }
    let on = PLATFORMS
        .iter()
        .position(|p| *p == args.platform)
        .unwrap_or(0);
    times[on] = binaries;
    let mut out = String::from(HEADER);
    for (platform, binaries) in PLATFORMS.iter().zip(times.iter()) {
        let mut binaries: Vec<&(String, Rows)> = binaries.iter().collect();
        binaries.sort_by(|a, b| a.0.cmp(&b.0));
        for (binary, rows) in binaries {
            let mut rows: Vec<&(String, (f64, i64))> = rows.iter().collect();
            rows.sort_by(|a, b| a.0.cmp(&b.0));
            for (test, (seconds, tests)) in rows {
                out.push_str(&format!(
                    "{platform}\t{binary}\t{test}\t{}\t{tests}\n",
                    fixed1(*seconds)
                ));
            }
        }
    }
    std::fs::write(&args.times, out)
        .map_err(|e| Failure::Crashed(crate::py::os_error(&e, std::path::Path::new(&args.times))))
}

fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) if n.is_f64() => "float",
        Value::Number(_) => "int",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

fn exception(kind: &str, message: &str) -> String {
    format!("{kind}({})", crate::py::repr(message))
}

fn index<'a>(value: &'a Value, key: &str) -> Result<&'a Value, String> {
    match value {
        Value::Object(map) => map.get(key).ok_or_else(|| exception("KeyError", key)),
        Value::Array(_) => Err(exception(
            "TypeError",
            "list indices must be integers or slices, not str",
        )),
        Value::String(_) => Err(exception(
            "TypeError",
            "string indices must be integers, not 'str'",
        )),
        other => Err(exception(
            "TypeError",
            &format!("'{}' object is not subscriptable", type_name(other)),
        )),
    }
}

fn items(value: &Value) -> Result<&serde_json::Map<String, Value>, String> {
    value.as_object().ok_or_else(|| {
        exception(
            "AttributeError",
            &format!("'{}' object has no attribute 'items'", type_name(value)),
        )
    })
}

fn listed(path: &str) -> Result<Vec<(String, Vec<String>)>, Failure> {
    let bytes = read_bounded(path, MAX_LIST_BYTES)?;
    let refuse = |e: String| -> Failure {
        Refused(format!(
            "{path} is not `cargo nextest list --message-format json` output: {e}"
        ))
        .into()
    };
    let doc: Value = serde_json::from_slice(&bytes)
        .map_err(|e| refuse(exception("JSONDecodeError", &e.to_string())))?;
    let suites = index(&doc, "rust-suites").and_then(items).map_err(refuse)?;
    let mut tests = Vec::new();
    for (binary, suite) in suites {
        let cases = index(suite, "testcases").and_then(items).map_err(refuse)?;
        let mut names = Vec::new();
        for (test, case) in cases {
            let status = index(case, "filter-match")
                .and_then(|m| index(m, "status"))
                .map_err(refuse)?;
            if status.as_str() == Some("matches") {
                names.push(test.clone());
            }
        }
        if names.is_empty() {
            continue;
        }
        checked(binary, "binary id")?;
        for name in &names {
            checked(name, "test name")?;
        }
        names.sort();
        tests.push((binary.clone(), names));
    }
    Ok(tests)
}

pub fn count(args: &Parsed) -> Result<String, Failure> {
    let total: usize = listed(&args.list)?.iter().map(|(_, n)| n.len()).sum();
    Ok(format!("{total}\n"))
}

struct Unit {
    seconds: f64,
    longest: f64,
    expr: String,
    tests: i64,
}

fn weigh(rows: &Rows, test: &str, skip_dry_runs: bool, binary: &str) -> f64 {
    if skip_dry_runs && binary == DRY_RUN_BINARY && test.starts_with(DRY_RUN_PREFIX) {
        return 0.0;
    }
    get(rows, test).map_or(0.0, |row| row.0)
}

fn units_of(times: &Binaries, tests: &[(String, Vec<String>)], skip_dry_runs: bool) -> Vec<Unit> {
    let rests: Vec<(f64, i64)> = times
        .iter()
        .flat_map(|(_, rows)| {
            rows.iter()
                .filter(|(name, _)| name == REST)
                .map(|(_, row)| *row)
        })
        .collect();
    let mean =
        fsum(rests.iter().map(|r| r.0)) / rests.iter().map(|r| r.1).sum::<i64>().max(1) as f64;
    let empty = Vec::new();
    let mut units = Vec::new();
    for (binary, names) in tests {
        let rows = get(times, binary).unwrap_or(&empty);
        let single: Vec<&String> = names
            .iter()
            .filter(|t| *t != REST && get(rows, t).is_some())
            .collect();
        for test in &single {
            let seconds = weigh(rows, test, skip_dry_runs, binary);
            units.push(Unit {
                seconds,
                longest: seconds,
                expr: format!("(binary_id(={binary}) & test(={test}))"),
                tests: 1,
            });
        }
        let rest = (names.len() - single.len()) as i64;
        if rest == 0 {
            continue;
        }
        let (total, recorded) = get(rows, REST)
            .copied()
            .unwrap_or((mean * rest as f64, rest));
        let seconds = total * rest as f64 / recorded.max(1) as f64;
        let expr = if single.is_empty() {
            format!("binary_id(={binary})")
        } else {
            let others: Vec<String> = single.iter().map(|t| format!("test(={t})")).collect();
            format!("(binary_id(={binary}) & not ({}))", others.join(" | "))
        };
        units.push(Unit {
            seconds,
            longest: seconds / rest as f64,
            expr,
            tests: rest,
        });
    }
    units
}

struct Load<'u> {
    work: f64,
    longest: f64,
    units: Vec<&'u Unit>,
    seconds: f64,
}

fn py_max(values: &[f64]) -> f64 {
    let mut best = values[0];
    for value in &values[1..] {
        if *value > best {
            best = *value;
        }
    }
    best
}

fn assign(units: &[Unit], shards: usize, threads: i64) -> Vec<Load<'_>> {
    let threads = threads as f64;
    let mut loads: Vec<Load> = (0..shards)
        .map(|_| Load {
            work: 0.0,
            longest: 0.0,
            units: Vec::new(),
            seconds: 0.0,
        })
        .collect();
    let mut order: Vec<&Unit> = units.iter().collect();
    order.sort_by(|a, b| {
        (-a.seconds)
            .partial_cmp(&-b.seconds)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.expr.cmp(&b.expr))
    });
    for unit in order {
        let finish = |load: &Load| {
            py_max(&[
                (load.work + unit.seconds) / threads,
                load.longest,
                unit.longest,
            ])
        };
        let mut best = 0;
        let mut best_key = (finish(&loads[0]), loads[0].work);
        for (k, load) in loads.iter().enumerate().skip(1) {
            let key = (finish(load), load.work);
            if key.0 < best_key.0 || (key.0 == best_key.0 && key.1 < best_key.1) {
                best = k;
                best_key = key;
            }
        }
        let load = &mut loads[best];
        load.work += unit.seconds;
        load.longest = py_max(&[load.longest, unit.longest]);
        load.units.push(unit);
    }
    for load in &mut loads {
        load.seconds = py_max(&[load.work / threads, load.longest]);
    }
    loads
}

fn shard_spec(text: &str) -> Result<(usize, usize), Refused> {
    let refused = || {
        Refused(format!(
            "--shard is {}; expected K/N with 1 <= K <= N",
            crate::py::repr(text)
        ))
    };
    let number = |part: &str| -> Option<usize> {
        let ok = part.starts_with(|c: char| ('1'..='9').contains(&c))
            && part.bytes().all(|b| b.is_ascii_digit());
        if ok { part.parse().ok() } else { None }
    };
    let (k, n) = text.split_once('/').ok_or_else(refused)?;
    match (number(k), number(n)) {
        (Some(k), Some(n)) if k <= n => Ok((k, n)),
        _ => Err(refused()),
    }
}

pub fn assign_cmd(args: &Parsed) -> Result<String, Failure> {
    let (shard, shards) = shard_spec(&args.shard)?;
    let tests = listed(&args.list)?;
    let times = platform_times(&args.times, &args.platform)?;
    let units = units_of(&times, &tests, args.skip_dry_runs);
    let loads = assign(&units, shards, args.threads.max(1));
    let mine = &loads[shard - 1];
    let count: i64 = mine.units.iter().map(|u| u.tests).sum();
    let mut exprs: Vec<&str> = mine.units.iter().map(|u| u.expr.as_str()).collect();
    exprs.sort();
    let filter = if exprs.is_empty() {
        "none()".to_string()
    } else {
        exprs.join(" | ")
    };
    Ok(format!("{count}\n{filter}\n"))
}

pub fn balance_cmd(args: &Parsed) -> Result<String, Failure> {
    let times = platform_times(&args.times, &args.platform)?;
    let mut units = Vec::new();
    for (binary, rows) in &times {
        for (test, (_, n)) in rows {
            let weight = weigh(rows, test, args.skip_dry_runs, binary);
            if *n == 0 {
                return Err(Failure::Crashed("float division by zero".into()));
            }
            units.push(Unit {
                seconds: weight,
                longest: weight / *n as f64,
                expr: format!("{binary} {test}"),
                tests: *n,
            });
        }
    }
    let shards = usize::try_from(args.shards.max(1)).unwrap_or(1);
    let mut out = String::new();
    for (k, load) in assign(&units, shards, args.threads.max(1))
        .iter()
        .enumerate()
    {
        out.push_str(&format!("{}\t{}\n", k + 1, fixed1(load.seconds)));
    }
    Ok(out)
}
