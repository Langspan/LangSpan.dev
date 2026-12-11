use super::{PLATFORMS, default_times, here};

const PROG: &str = "gate-checks ci-shards";
const COMMANDS: [&str; 5] = ["record", "assign", "count", "balance", "select"];
const HELP: &str = "\
Give each CI test shard an even share of the measured test time (#486).

nextest's own partitions (hash, count, slice) split by name or position and
ignore how long a test takes, so one shard could get several of the slowest
tests. This command assigns them from the times in scripts/ci-test-times.tsv
and prints a nextest filterset for one shard.

  record --platform P JUNIT...  Replace platform P's rows of the times file
                                with the times in full runs' JUnit reports
                                (one per shard); a test in several runs gets
                                its mean. Record from runs with the
                                benchmark dry runs on.
  assign [--platform P] --shard K/N LIST_JSON
                                Print shard K's expected test count, then its
                                filterset, for `cargo nextest list
                                --message-format json` output LIST_JSON.
                                The platform defaults to this machine's.
  count LIST_JSON               Print how many tests LIST_JSON selects.
  balance [--platform P] --shards N
                                Print each shard's expected seconds, from the
                                times file alone.
  select --event E [--root DIR] (--from A --to B | --paths-file F | PATH...)
                                Print which tests a change needs. Only a pull
                                request that touches test targets alone
                                narrows: to those targets, every target that
                                reads the test tree, and ratchets. Anything
                                else runs the full suite.

A unit is one test the times file names, or the rest of a binary's tests.
Units go longest first to the shard that would then finish first; ties go
to the lower shard, so every shard computes the same assignment. Each listed
test is in exactly one unit, so the shards together run every test once.
A test or binary the file doesn't name still runs: it goes with the rest of
its binary, or as a binary of its own weighed at the platform's mean time
of the tests not named singly.

Options: --times FILE (default scripts/ci-test-times.tsv); --skip-dry-runs,
when LANGSPAN_BENCH_DRY_RUNS=skip makes the benchmark dry runs return at
once; --threads N, the tests one shard runs at once (default: the
platform's on CI's standard runners, 4 on Linux and 3 on macOS, never this
machine's, so every shard of a platform computes the same assignment
whatever runner it lands on).
";

pub struct Exit {
    pub code: i32,
    pub text: String,
}

#[derive(Default)]
pub struct Parsed {
    pub times: String,
    pub command: String,
    pub platform: String,
    pub skip_dry_runs: bool,
    pub threads: i64,
    pub shard: String,
    pub shards: i64,
    pub list: String,
    pub junit: Vec<String>,
    pub event: String,
    pub root: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub paths_file: Option<String>,
    pub github: bool,
    pub paths: Vec<String>,
}

enum Kind {
    Text,
    Int,
    Choice(&'static [&'static str]),
}

struct Spec {
    options: &'static [(&'static str, Kind, bool)],
    flags: &'static [&'static str],
    positional: &'static str,
    many: Option<bool>,
}

fn spec(command: &str) -> Spec {
    match command {
        "record" => Spec {
            options: &[("--platform", Kind::Choice(&PLATFORMS), true)],
            flags: &[],
            positional: "junit",
            many: Some(true),
        },
        "assign" => Spec {
            options: &[
                ("--platform", Kind::Choice(&PLATFORMS), false),
                ("--threads", Kind::Int, false),
                ("--shard", Kind::Text, true),
            ],
            flags: &["--skip-dry-runs"],
            positional: "list",
            many: None,
        },
        "balance" => Spec {
            options: &[
                ("--platform", Kind::Choice(&PLATFORMS), false),
                ("--threads", Kind::Int, false),
                ("--shards", Kind::Int, true),
            ],
            flags: &["--skip-dry-runs"],
            positional: "",
            many: None,
        },
        "count" => Spec {
            options: &[],
            flags: &[],
            positional: "list",
            many: None,
        },
        _ => Spec {
            options: &[
                ("--event", Kind::Text, true),
                ("--root", Kind::Text, false),
                ("--from", Kind::Text, false),
                ("--to", Kind::Text, false),
                ("--paths-file", Kind::Text, false),
                ("--format", Kind::Choice(&["json", "github"]), false),
            ],
            flags: &[],
            positional: "paths",
            many: Some(false),
        },
    }
}

fn usage(command: Option<&str>) -> String {
    let Some(command) = command else {
        return format!(
            "usage: {PROG} [-h] [--times TIMES] {{{}}} ...\n",
            COMMANDS.join(",")
        );
    };
    let spec = spec(command);
    let mut parts = vec!["[-h]".to_string()];
    for (name, kind, required) in spec.options {
        let meta = match kind {
            Kind::Choice(choices) => format!("{{{}}}", choices.join(",")),
            _ => name
                .trim_start_matches('-')
                .replace('-', "_")
                .to_uppercase(),
        };
        let part = format!("{name} {meta}");
        parts.push(if *required { part } else { format!("[{part}]") });
    }
    for flag in spec.flags {
        parts.push(format!("[{flag}]"));
    }
    match spec.many {
        Some(true) => parts.push(format!("{0} [{0} ...]", spec.positional)),
        Some(false) => parts.push(format!("[{} ...]", spec.positional)),
        None if !spec.positional.is_empty() => parts.push(spec.positional.into()),
        None => {}
    }
    format!("usage: {PROG} {command} {}\n", parts.join(" "))
}

fn error(command: Option<&str>, message: &str) -> Exit {
    let prog = command.map_or(PROG.to_string(), |c| format!("{PROG} {c}"));
    Exit {
        code: 2,
        text: format!("{}{prog}: error: {message}\n", usage(command)),
    }
}

fn looks_negative(arg: &str) -> bool {
    arg.strip_prefix('-')
        .is_some_and(|rest| !rest.is_empty() && rest.parse::<f64>().is_ok())
}

fn is_option(arg: &str) -> bool {
    arg.len() > 1 && arg.starts_with('-') && !looks_negative(arg)
}

pub fn python_int(text: &str) -> Option<i64> {
    let text = crate::py::strip(text);
    let (sign, digits) = match text.as_bytes().first() {
        Some(b'-') => (-1, &text[1..]),
        Some(b'+') => (1, &text[1..]),
        _ => (1, text),
    };
    if digits.is_empty()
        || digits.starts_with('_')
        || digits.ends_with('_')
        || digits.contains("__")
        || !digits.chars().all(|c| c.is_ascii_digit() || c == '_')
    {
        return None;
    }
    digits
        .replace('_', "")
        .parse::<i64>()
        .ok()
        .map(|n| sign * n)
}

pub fn parse(argv: &[String]) -> Result<Parsed, Exit> {
    let mut parsed = Parsed {
        times: default_times(),
        ..Parsed::default()
    };
    let mut at = 0;
    while at < argv.len() {
        let arg = argv[at].as_str();
        if arg == "-h" || arg == "--help" {
            return Err(Exit {
                code: 0,
                text: format!("{}\n{HELP}", usage(None)),
            });
        }
        if arg == "--times" {
            match argv.get(at + 1) {
                Some(value) if !is_option(value) => parsed.times = value.clone(),
                _ => return Err(error(None, "argument --times: expected one argument")),
            }
            at += 2;
            continue;
        }
        if let Some(value) = arg.strip_prefix("--times=") {
            parsed.times = value.into();
            at += 1;
            continue;
        }
        if is_option(arg) {
            at += 1;
            continue;
        }
        break;
    }
    let Some(command) = argv.get(at).map(String::as_str) else {
        return Err(error(None, "the following arguments are required: command"));
    };
    if !COMMANDS.contains(&command) {
        let choices: Vec<String> = COMMANDS.iter().map(|c| crate::py::repr(c)).collect();
        return Err(error(
            None,
            &format!(
                "argument command: invalid choice: {} (choose from {})",
                crate::py::repr(command),
                choices.join(", ")
            ),
        ));
    }
    let stray: Vec<&str> = argv[..at]
        .iter()
        .map(String::as_str)
        .filter(|a| is_option(a) && *a != "--times" && !a.starts_with("--times="))
        .collect();
    parsed.command = command.into();
    let rest = &argv[at + 1..];
    let spec = spec(command);
    let mut values: Vec<(&str, String)> = Vec::new();
    let mut flags: Vec<&str> = Vec::new();
    let mut positionals: Vec<String> = Vec::new();
    let mut unknown: Vec<String> = stray.iter().map(|s| s.to_string()).collect();
    let mut only_positional = false;
    let mut i = 0;
    while i < rest.len() {
        let arg = rest[i].as_str();
        i += 1;
        if only_positional || !is_option(arg) {
            positionals.push(arg.into());
            continue;
        }
        if arg == "--" {
            only_positional = true;
            continue;
        }
        if arg == "-h" || arg == "--help" {
            return Err(Exit {
                code: 0,
                text: usage(Some(command)),
            });
        }
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value.to_string())),
            _ => (arg, None),
        };
        if let Some(flag) = spec.flags.iter().find(|f| **f == name) {
            if inline.is_some() {
                return Err(error(
                    Some(command),
                    &format!(
                        "argument {flag}: ignored explicit argument {}",
                        crate::py::repr(inline.as_deref().unwrap_or(""))
                    ),
                ));
            }
            flags.push(flag);
            continue;
        }
        let Some((option, kind, _)) = spec.options.iter().find(|o| o.0 == name) else {
            unknown.push(arg.into());
            continue;
        };
        let value = match inline {
            Some(value) => value,
            None => match rest.get(i) {
                Some(value) if !is_option(value) => {
                    i += 1;
                    value.clone()
                }
                _ => {
                    return Err(error(
                        Some(command),
                        &format!("argument {option}: expected one argument"),
                    ));
                }
            },
        };
        match kind {
            Kind::Int if python_int(&value).is_none() => {
                return Err(error(
                    Some(command),
                    &format!(
                        "argument {option}: invalid int value: {}",
                        crate::py::repr(&value)
                    ),
                ));
            }
            Kind::Choice(choices) if !choices.contains(&value.as_str()) => {
                let listed: Vec<String> = choices.iter().map(|c| crate::py::repr(c)).collect();
                return Err(error(
                    Some(command),
                    &format!(
                        "argument {option}: invalid choice: {} (choose from {})",
                        crate::py::repr(&value),
                        listed.join(", ")
                    ),
                ));
            }
            _ => {}
        }
        values.retain(|(n, _)| n != option);
        values.push((option, value));
    }
    let value = |name: &str| {
        values
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| v.clone())
    };
    let mut missing: Vec<String> = Vec::new();
    for (name, _, required) in spec.options {
        let defaulted = *name == "--platform" && here().is_some();
        if (*required || (*name == "--platform" && !defaulted)) && value(name).is_none() {
            missing.push((*name).into());
        }
    }
    match spec.many {
        None if !spec.positional.is_empty() => {
            if positionals.is_empty() {
                missing.push(spec.positional.into());
            } else {
                unknown.extend(positionals.drain(1..));
            }
        }
        None => unknown.append(&mut positionals),
        Some(true) if positionals.is_empty() => missing.push(spec.positional.into()),
        Some(_) => {}
    }
    if !missing.is_empty() {
        return Err(error(
            Some(command),
            &format!(
                "the following arguments are required: {}",
                missing.join(", ")
            ),
        ));
    }
    if !unknown.is_empty() {
        return Err(error(
            None,
            &format!("unrecognized arguments: {}", unknown.join(" ")),
        ));
    }
    parsed.platform = value("--platform").unwrap_or_else(|| here().unwrap_or("").into());
    parsed.skip_dry_runs = flags.contains(&"--skip-dry-runs");
    parsed.threads = match value("--threads").and_then(|t| python_int(&t)) {
        Some(threads) => threads,
        None if parsed.platform == "macos" => 3,
        None => 4,
    };
    parsed.shard = value("--shard").unwrap_or_default();
    parsed.shards = value("--shards").and_then(|t| python_int(&t)).unwrap_or(1);
    parsed.event = value("--event").unwrap_or_default();
    parsed.root = value("--root");
    parsed.from = value("--from");
    parsed.to = value("--to");
    parsed.paths_file = value("--paths-file");
    parsed.github = value("--format").as_deref() == Some("github");
    if command == "record" {
        parsed.junit = positionals;
    } else if command == "select" {
        parsed.paths = positionals;
    } else if let Some(list) = positionals.into_iter().next() {
        parsed.list = list;
    }
    Ok(parsed)
}
