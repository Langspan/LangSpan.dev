//! The `langspan` command's flags and option parsing (issues #297, #300).
//! A module of the binary, not the library: only `main.rs` reads it.

use std::{collections::BTreeMap, path::PathBuf};

/// The flags one command takes, read once its words are known: a new flag
/// is added to its command's entry in [`COMMANDS`].
pub(crate) struct Flags {
    /// Whether the command's words name this entry: all of them, and
    /// those before a `--`.
    form: fn(&[&str], &[&str]) -> bool,
    /// Flags without a value.
    switches: &'static [&'static str],
    /// Flags that take a value.
    values: &'static [&'static str],
    /// Whether `run` lets `--apply` through to the command.
    pub(crate) apply: bool,
    pub(crate) symbol: Repeat,
    pub(crate) tag: Repeat,
}

/// How often a command takes `--symbol` or `--tag`.
#[derive(Clone, Copy)]
pub(crate) enum Repeat {
    No,
    /// At most once; the text says why.
    Once(&'static str),
    Any,
}

impl Repeat {
    pub(crate) fn check(self, name: &str, given: usize) -> Result<(), langspan::Error> {
        match self {
            Repeat::No if given > 0 => {
                Err(format!("option {name} is not valid for this command").into())
            }
            Repeat::Once(why) if given > 1 => Err(why.into()),
            _ => Ok(()),
        }
    }
}

impl Flags {
    /// A command with no flags of its own.
    const NONE: Flags = Flags {
        form: |_, _| false,
        switches: &[],
        values: &[],
        apply: false,
        symbol: Repeat::No,
        tag: Repeat::No,
    };
}

/// Flags every command reads: `--state-dir`, and the `--request-id` of a
/// request to the coordinator. `--json`, `--apply`, `--symbol` and
/// `--tag` are the parser's own; `-m` is `--message`.
const EVERY_COMMAND: &[&str] = &["--state-dir", "--request-id"];

/// The installers' options for the hosts they set up.
const INSTALL_VALUES: &[&str] = &[
    "--home",
    "--hosts",
    "--grok",
    "--prompt-summary",
    "--presence",
    "--presence-minutes",
    "--outline-reads",
    "--usage",
    "--statusline",
    "--mcp-tools",
    "--accept-push",
];

/// What each command takes. A form that decides `--apply`, `--symbol` or
/// `--tag` matches the words exactly as the command's dispatch in `run`
/// does; the first match wins.
const COMMANDS: &[Flags] = &[
    Flags {
        form: |words, _| words.starts_with(&["swarm", "end"]),
        switches: &["--yes"],
        values: &["--session", "--summary"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words.starts_with(&["swarm", "stop"]),
        switches: &["--yes"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words.starts_with(&["swarm", "attach"]),
        values: &["--member"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words.starts_with(&["swarm", "message"]),
        values: &["--to"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words.starts_with(&["swarm", "view"]),
        switches: &["--follow"],
        values: &["--member"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words == ["swarm", "add"],
        values: &["--session", "--host"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words == ["swarm", "join"],
        values: &["--session"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words == ["swarm", "start"],
        switches: &["--headless"],
        values: &["--lead", "--with", "--goal"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| matches!(words, ["session", "start", _, _]),
        switches: &["--headless"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words == ["task", "list"],
        values: &["--session", "--after"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| matches!(words, ["task", "block", _]),
        values: &["--session", "--reason"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| matches!(words, ["task", "verify", _]),
        values: &["--session", "--evidence"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| {
            matches!(
                words,
                ["task", "add" | "claim" | "release" | "done" | "reopen", _]
            )
        },
        values: &["--session"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words.first() == Some(&"hook"),
        values: &[
            "--event",
            "--workspace",
            "--root",
            "--mode",
            "--caller",
            "--ttl-ms",
            "--budget-ms",
            "--prompt-summary",
            "--code-briefing",
            "--presence",
            "--presence-minutes",
            "--outline-reads",
            "--usage",
        ],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words == ["install"],
        switches: &["--skill"],
        values: INSTALL_VALUES,
        apply: true,
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words == ["uninstall"],
        switches: &["--skill", "--purge"],
        values: INSTALL_VALUES,
        apply: true,
        ..Flags::NONE
    },
    Flags {
        form: |words, _| {
            matches!(words, ["hooks", "install" | "remove", host]
                if langspan::install::Vendor::from_name(host).is_some()
                    || langspan::install::is_gemini(host))
        },
        switches: &["--skill"],
        values: &[
            "--root",
            "--settings",
            "--workspace",
            "--prompt-summary",
            "--code-briefing",
            "--presence",
            "--presence-minutes",
            "--outline-reads",
            "--usage",
        ],
        apply: true,
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words == ["setup"],
        switches: &["--yes", "--skill", "--verbose", "--interactive"],
        values: INSTALL_VALUES,
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words == ["setup", "repository"],
        switches: &["--yes", "--quarantine", "--release-branch"],
        values: &["--remote", "--onto", "--check"],
        ..Flags::NONE
    },
    Flags {
        form: |words, before| words.first() == Some(&"guidance") && words.len() == before.len(),
        switches: &["--create"],
        values: &["--format", "--root", "--file"],
        apply: true,
        ..Flags::NONE
    },
    Flags {
        form: |_, before| before == ["doctor"],
        values: &["--root", "--home"],
        ..Flags::NONE
    },
    Flags {
        form: |_, before| before.first() == Some(&"doctor") && before.get(1) == Some(&"restore"),
        values: &["--root"],
        apply: true,
        ..Flags::NONE
    },
    Flags {
        form: |_, before| before == ["hosts"],
        values: &["--home"],
        ..Flags::NONE
    },
    Flags {
        form: |_, before| matches!(before, ["check", "auto", _]),
        switches: &["--off"],
        values: &["--name", "--timeout-s"],
        ..Flags::NONE
    },
    Flags {
        form: |_, before| matches!(before, ["wake", "enable", _]),
        values: &["--host", "--after-s", "--max-per-day", "--run-limit-s"],
        ..Flags::NONE
    },
    Flags {
        form: |_, before| matches!(before, ["check", "flaky", _]),
        values: &["--name", "--forget"],
        ..Flags::NONE
    },
    Flags {
        form: |_, before| matches!(before, ["check", "run" | "status", _]),
        values: &["--name", "--timeout-s"],
        ..Flags::NONE
    },
    Flags {
        form: |_, before| matches!(before, ["integrate", "check", _, ..]),
        switches: &["--rebase", "--adapt-renames", "--symbols"],
        values: &["--name", "--onto", "--remote", "--timeout-s", "--session"],
        ..Flags::NONE
    },
    Flags {
        form: |_, before| matches!(before, ["land", _, ..]),
        switches: &[
            "--check-again",
            "--rebase",
            "--adapt-renames",
            "--submit",
            "--alone",
            "--ready",
        ],
        values: &[
            "--name",
            "--onto",
            "--remote",
            "--timeout-s",
            "--session",
            "--wait-s",
            "--root",
        ],
        apply: true,
        ..Flags::NONE
    },
    Flags {
        form: |_, before| matches!(before, ["ship", _, ..]),
        switches: &["--sync", "--pr"],
        values: &["--remote", "--root", "--title", "--body-file", "--base"],
        ..Flags::NONE
    },
    Flags {
        form: |_, before| before.starts_with(&["dispatch", "record-failure"]),
        values: &["--check", "--definition", "--tree", "--cause"],
        ..Flags::NONE
    },
    Flags {
        form: |_, before| before == ["dispatch", "run"],
        switches: &["--once", "--dry-run"],
        values: &[
            "--queue",
            "--max",
            "--parked",
            "--prompt",
            "--host",
            "--host-settings",
            "--model",
            "--strong-model",
            "--refill",
            "--every-s",
            "--root",
        ],
        ..Flags::NONE
    },
    Flags {
        form: |_, before| {
            matches!(
                before,
                ["dispatch", "worker-commit", "enable" | "disable" | "status"]
            )
        },
        values: &["--root", "--branch"],
        ..Flags::NONE
    },
    Flags {
        form: |_, before| before.starts_with(&["dispatch", "worker-commit", "request"]),
        values: &["--message", "--path"],
        ..Flags::NONE
    },
    Flags {
        form: |_, before| before == ["catch-up"],
        switches: &["--upstream-wins"],
        values: &["--remote", "--onto", "--root", "--timeout-s"],
        ..Flags::NONE
    },
    Flags {
        form: |_, before| before == ["promote"],
        switches: &["--merge", "--dry-run", "--follow"],
        values: &["--root"],
        ..Flags::NONE
    },
    Flags {
        form: |_, before| matches!(before, ["land-queue" | "land-cancel", _]),
        values: &["--onto"],
        ..Flags::NONE
    },
    Flags {
        form: |_, before| before == ["watch"],
        switches: &["--ndjson"],
        values: &["--root", "--max-lines"],
        ..Flags::NONE
    },
    Flags {
        form: |_, before| before == ["statusline"],
        values: &["--root", "--deadline-ms", "--width"],
        ..Flags::NONE
    },
    Flags {
        form: |_, before| before == ["count"],
        values: &["--month"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| matches!(words, ["collisions", _]),
        switches: &["--open"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| {
            matches!(
                words,
                ["collision", "resolve", _, _] | ["session", "end", _]
            )
        },
        values: &["--session"],
        ..Flags::NONE
    },
    Flags {
        form: |_, before| matches!(before, ["git-trouble", _]),
        values: &["--weeks"],
        ..Flags::NONE
    },
    Flags {
        form: |_, before| before == ["tokens"],
        values: &["--onto", "--days", "--root"],
        ..Flags::NONE
    },
    Flags {
        form: |_, before| matches!(before, ["notify", _]),
        values: &["--sound"],
        ..Flags::NONE
    },
    Flags {
        form: |_, before| before.first() == Some(&"commit"),
        switches: &["--mine", "--same-task", "--shared"],
        values: &[
            "--wait-s",
            "--message",
            "--root",
            "--session",
            "--adopt",
            "--handoff",
            "--report",
        ],
        ..Flags::NONE
    },
    Flags {
        form: |_, before| matches!(before, ["git-hook", "install" | "remove"]),
        values: &["--root"],
        apply: true,
        ..Flags::NONE
    },
    Flags {
        form: |_, before| before == ["git-hook", "run", "pre-commit"],
        values: &["--root"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words.first() == Some(&"adopt"),
        values: &["--root", "--session"],
        ..Flags::NONE
    },
    Flags {
        form: |_, before| before == ["status"],
        switches: &["--mine", "--all"],
        values: &["--root", "--session", "--after"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words == ["dashboard"],
        switches: &["--open"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words == ["mcp"],
        values: &["--tools", "--host", "--accept-push"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words == ["workspace", "list"],
        values: &["--after"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words.starts_with(&["workspace", "move"]),
        switches: &["--switch"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| matches!(words, ["workspace", "remove", _]),
        apply: true,
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words.starts_with(&["intent", "set"]),
        values: &[
            "--summary",
            "--changes",
            "--reads",
            "--kind",
            "--to",
            "--ttl-ms",
        ],
        symbol: Repeat::Once("an intent's typed part names one symbol: give --symbol once"),
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words.starts_with(&["gate", "status"]),
        values: &["--root"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words.first() == Some(&"release"),
        values: &["--session"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words.first() == Some(&"claim"),
        switches: &["--shared"],
        values: &["--session", "--ttl-ms"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words.first() == Some(&"admit"),
        values: &["--ttl-ms"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words.first() == Some(&"brief"),
        switches: &["--recent", "--wait"],
        values: &["--max-peers"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words.starts_with(&["remote", "enable"]),
        switches: &["--publish-as-branch"],
        values: &[
            "--root",
            "--remote",
            "--name",
            "--share-task",
            "--share-messages",
        ],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words.starts_with(&["remote", "sent"]),
        values: &["--limit"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words.starts_with(&["graph", "symbol"]),
        switches: &["--detail", "--rank", "--renamed"],
        values: &["--limit", "--session"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| {
            words.starts_with(&["graph", "references"])
                || words.starts_with(&["graph", "blind-spots"])
        },
        values: &["--limit"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words.starts_with(&["graph", "impact"]),
        values: &["--limit", "--depth"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words.starts_with(&["graph", "path"]),
        values: &["--max-hops"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words.starts_with(&["graph", "map"]),
        values: &["--depth"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words.starts_with(&["graph", "export"]),
        values: &["--out"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words.starts_with(&["plan"]),
        values: &["--units"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| matches!(words, ["graph", "import", _]),
        values: &["--in"],
        apply: true,
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words.starts_with(&["graph", "history"]),
        values: &["--path", "--limit", "--before"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| matches!(words, ["refactor", "rename", _]),
        values: &["--to", "--session"],
        apply: true,
        symbol: Repeat::Once("a rename names one definition: give --symbol once"),
        ..Flags::NONE
    },
    Flags {
        form: |words, _| matches!(words, ["refactor", "add-parameter", _]),
        values: &["--parameter", "--default", "--session"],
        apply: true,
        symbol: Repeat::Once("a parameter is added to one definition: give --symbol once"),
        ..Flags::NONE
    },
    Flags {
        form: |words, _| matches!(words, ["refactor", "move", _]),
        values: &["--to", "--session"],
        apply: true,
        symbol: Repeat::Once("a move names one definition: give --symbol once"),
        ..Flags::NONE
    },
    Flags {
        form: |words, _| matches!(words, ["refactor", "recipe", _]),
        values: &["--name", "--session"],
        apply: true,
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words.first() == Some(&"check-write"),
        symbol: Repeat::Any,
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words.first() == Some(&"recap"),
        switches: &["--since-away"],
        values: &["--since-seq"],
        tag: Repeat::Once("recap filters by one tag: give --tag once"),
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words.first() == Some(&"decide"),
        values: &["--keep", "--avoid", "--session"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words.first() == Some(&"remember"),
        switches: &["--tripwire"],
        values: &["--session"],
        symbol: Repeat::Once("a note is anchored to one definition: give --symbol once"),
        tag: Repeat::Any,
        ..Flags::NONE
    },
    Flags {
        form: |words, _| {
            matches!(
                words.first(),
                Some(&"trail" | &"events" | &"changes" | &"recall")
            )
        },
        values: &["--after", "--limit", "--path"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words == ["report", "ledger"],
        values: &[
            "--since", "--until", "--rev", "--runs", "--junit", "--issues", "--out", "--root",
        ],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words == ["report", "touches"],
        values: &[
            "--repo", "--from", "--person", "--since", "--limit", "--save",
        ],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| matches!(words.first(), Some(&"today" | &"report" | &"usage")),
        values: &["--since"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words.starts_with(&["policy", "set"]),
        values: &["--wait-ms"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| words.first() == Some(&"message"),
        values: &["--from", "--to", "--remote", "--to-symbol"],
        switches: &["--to-path", "--now"],
        ..Flags::NONE
    },
    Flags {
        form: |words, _| {
            words.starts_with(&["messages", "status"])
                || words.starts_with(&["messages", "retract"])
        },
        values: &["--from"],
        ..Flags::NONE
    },
    Flags {
        form: |_, before| before == ["replay"],
        values: &["--at", "--session"],
        ..Flags::NONE
    },
    Flags {
        form: |_, before| before == ["compact"],
        values: &["--keep-days"],
        apply: true,
        ..Flags::NONE
    },
    Flags {
        form: |_, before| before == ["review"],
        values: &["--since", "--to", "--root", "--workspace"],
        ..Flags::NONE
    },
    Flags {
        form: |_, before| before == ["review", "handoff"],
        switches: &["--submit"],
        values: &[
            "--session",
            "--summary",
            "--checking-for",
            "--unverified",
            "--concern",
            "--rev",
            "--root",
        ],
        ..Flags::NONE
    },
    Flags {
        form: |_, before| matches!(before, ["review", "resolve", _]),
        values: &["--disposition", "--evidence", "--note", "--root"],
        ..Flags::NONE
    },
];

/// The flags of the command `words` name: all the words, and `before`,
/// those before a `--`.
pub(crate) fn flags_of(words: &[&str], before: &[&str]) -> &'static Flags {
    COMMANDS
        .iter()
        .find(|flags| (flags.form)(words, before))
        .unwrap_or(&Flags::NONE)
}

/// Whether some command declares `name` as a flag that takes a value
/// (`Some(true)`) or none (`Some(false)`). The parser reads this before
/// the command's words are known.
pub(crate) fn takes_value(name: &str) -> Option<bool> {
    let name = if name == "-m" { "--message" } else { name };
    if EVERY_COMMAND.contains(&name) || COMMANDS.iter().any(|flags| flags.values.contains(&name)) {
        Some(true)
    } else if COMMANDS.iter().any(|flags| flags.switches.contains(&name)) {
        Some(false)
    } else {
        None
    }
}

pub(crate) struct ParsedOptions {
    pub(crate) args: Vec<String>,
    /// Everything after a literal `--`: a check's command line.
    pub(crate) command: Vec<String>,
    pub(crate) options: BTreeMap<String, String>,
    /// Each `--symbol NAME`, in order: one of the two options that may
    /// repeat.
    pub(crate) symbols: Vec<String>,
    /// Each `--tag TAG`, in order (`remember`; `recap` takes one).
    pub(crate) tags: Vec<String>,
    pub(crate) json: bool,
    pub(crate) apply: bool,
}

pub(crate) fn parse_options(input: Vec<String>) -> Result<ParsedOptions, langspan::Error> {
    let mut positionals = Vec::new();
    let mut command = Vec::new();
    let mut options = BTreeMap::new();
    let mut symbols = Vec::new();
    let mut tags = Vec::new();
    let mut json = false;
    let mut apply = false;
    let mut raw = false;
    let mut input = input.into_iter();
    while let Some(arg) = input.next() {
        if raw {
            command.push(arg.clone());
            positionals.push(arg);
            continue;
        }
        match arg.as_str() {
            "--" => raw = true,
            "--json" => json = true,
            "--symbol" => symbols.push(input.next().ok_or("--symbol needs a value")?),
            "--tag" => tags.push(input.next().ok_or("--tag needs a value")?),
            "--apply" => apply = true,
            name if takes_value(name) == Some(false) => {
                if options.insert(arg.clone(), String::new()).is_some() {
                    return Err(format!("duplicate option {arg}").into());
                }
            }
            name if takes_value(name) == Some(true) => {
                let arg = if arg == "-m" {
                    "--message".to_owned()
                } else {
                    arg
                };
                let value = input.next().ok_or_else(|| format!("{arg} needs a value"))?;
                if matches!(arg.as_str(), "--concern" | "--path") && value.contains('\n') {
                    return Err(format!("{arg} must not contain a line break").into());
                }
                if let Some(earlier) = options.get_mut(&arg) {
                    let separator = match arg.as_str() {
                        "--message" => "\n\n",
                        "--keep" | "--avoid" | "--concern" | "--path" | "--person" => "\n",
                        _ => return Err(format!("duplicate option {arg}").into()),
                    };
                    earlier.push_str(separator);
                    earlier.push_str(&value);
                } else {
                    options.insert(arg, value);
                }
            }
            _ if arg.starts_with('-') => {
                return Err(format!(
                    "unknown option {arg}; use -- before a filename beginning with '-' "
                )
                .into());
            }
            _ => positionals.push(arg),
        }
    }
    Ok(ParsedOptions {
        args: positionals,
        command,
        options,
        symbols,
        tags,
        json,
        apply,
    })
}
/// A required file option as an absolute path, so the daemon, which runs
/// in another directory, opens the file the owner named.
pub(crate) fn absolute_option(
    options: &mut BTreeMap<String, String>,
    name: &str,
) -> Result<String, langspan::Error> {
    let value = options
        .remove(name)
        .ok_or_else(|| format!("{name} FILE is required"))?;
    let path = std::path::absolute(&value).map_err(|e| format!("cannot resolve {name}: {e}"))?;
    path.into_os_string()
        .into_string()
        .map_err(|_| format!("{name} must be a UTF-8 path").into())
}

/// The planned units of `plan --units FILE`: a JSON array of units, or an
/// object holding it as `units`. Read here, in the caller's directory, and
/// bounded before it is read.
pub(crate) fn plan_units(
    options: &mut BTreeMap<String, String>,
) -> Result<Vec<langspan_core::PlanUnit>, langspan::Error> {
    use std::io::Read;
    const MAX_BYTES: u64 = 1 << 20;
    let name = options
        .remove("--units")
        .ok_or("--units FILE.json is required")?;
    let mut bytes = Vec::new();
    std::fs::File::open(&name)
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("cannot read --units {name}: {e}"))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(format!("--units {name} is over 1 MiB; split the plan").into());
    }
    #[derive(serde::Deserialize)]
    #[serde(untagged)]
    enum Units {
        List(Vec<langspan_core::PlanUnit>),
        Wrapped { units: Vec<langspan_core::PlanUnit> },
    }
    match serde_json::from_slice(&bytes)
        .map_err(|e| format!("--units {name} is not a list of units: {e}"))?
    {
        Units::List(units) | Units::Wrapped { units } => Ok(units),
    }
}

pub(crate) fn number(
    options: &mut BTreeMap<String, String>,
    name: &str,
    default: u64,
) -> Result<u64, langspan::Error> {
    match options.remove(name) {
        None => Ok(default),
        Some(value) => value
            .parse()
            .map_err(|_| format!("{name} must be an integer").into()),
    }
}

pub(crate) fn state_dir(
    options: &mut BTreeMap<String, String>,
) -> Result<PathBuf, langspan::Error> {
    state_dir_from(
        options.remove("--state-dir"),
        |name| std::env::var_os(name),
        cfg!(windows),
    )
}

fn state_dir_from(
    option: Option<String>,
    env: impl Fn(&str) -> Option<std::ffi::OsString>,
    windows: bool,
) -> Result<PathBuf, langspan::Error> {
    option
        .map(PathBuf::from)
        .or_else(|| {
            env("LANGSPAN_STATE_DIR")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        })
        .or_else(|| langspan::install::default_state_dir_from(&env, windows))
        .ok_or_else(|| "choose --state-dir; no state directory environment is available".into())
}

#[cfg(test)]
mod option_tests {
    use std::{ffi::OsString, path::PathBuf};

    fn parsed(input: &[&str]) -> std::collections::BTreeMap<String, String> {
        super::parse_options(input.iter().map(|s| s.to_string()).collect())
            .unwrap()
            .options
    }

    #[test]
    fn worker_commit_request_joins_message_paragraphs_and_preserves_paths() {
        let options = parsed(&[
            "dispatch",
            "worker-commit",
            "request",
            "-m",
            "A",
            "--path",
            "one",
            "--message",
            "B",
            "--path",
            "two",
        ]);
        assert_eq!(options["--message"], "A\n\nB");
        assert_eq!(options["--path"], "one\ntwo");
    }

    #[test]
    fn duplicate_session_keeps_its_error() {
        let args = ["commit", "--mine", "--session", "one", "--session", "two"];
        let error = super::parse_options(args.into_iter().map(String::from).collect())
            .err()
            .expect("duplicate --session must fail");
        assert_eq!(error.to_string(), "duplicate option --session");
    }

    #[test]
    fn state_dir_falls_back_through_options_and_environment() {
        fn lookup<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| OsString::from(value))
            }
        }
        assert_eq!(
            super::state_dir_from(Some("/opt/s".into()), lookup(&[("HOME", "/h")]), false).unwrap(),
            PathBuf::from("/opt/s")
        );
        assert_eq!(
            super::state_dir_from(
                None,
                lookup(&[("HOME", "/h"), ("LOCALAPPDATA", "/la")]),
                true
            )
            .unwrap(),
            PathBuf::from("/h").join(".local/state/langspan")
        );
        assert_eq!(
            super::state_dir_from(
                None,
                lookup(&[("LOCALAPPDATA", r"C:\Users\u\AppData\Local")]),
                true,
            )
            .unwrap(),
            PathBuf::from(r"C:\Users\u\AppData\Local").join("langspan")
        );
        assert_eq!(
            super::state_dir_from(None, lookup(&[("USERPROFILE", r"C:\Users\u")]), true).unwrap(),
            PathBuf::from(r"C:\Users\u").join(".local/state/langspan")
        );
        assert!(
            super::state_dir_from(
                None,
                lookup(&[("LOCALAPPDATA", r"C:\Users\u\AppData\Local")]),
                false,
            )
            .is_err()
        );
        assert!(super::state_dir_from(None, lookup(&[]), true).is_err());
        let swarm = [
            ("HOME", "/h"),
            ("LANGSPAN_STATE_DIR", "/swarm"),
            ("XDG_STATE_HOME", "/x"),
        ];
        for named in ["/h/.local/state/langspan", "/x/langspan", "/opt/s"] {
            for env in [&swarm[..2], &swarm[..]] {
                assert_eq!(
                    super::state_dir_from(Some(named.into()), lookup(env), false).unwrap(),
                    PathBuf::from(named)
                );
            }
        }
        assert_eq!(
            super::state_dir_from(None, lookup(&swarm), false).unwrap(),
            PathBuf::from("/swarm")
        );
    }

    #[test]
    fn flags_and_values_from_setup_brief_retention_and_guidance_all_parse() {
        let options = parsed(&[
            "x",
            "--yes",
            "--recent",
            "--create",
            "--event",
            "e",
            "--before",
            "b",
            "--keep-days",
            "7",
            "--month",
            "2026-11",
            "--format",
            "cursor",
            "--file",
            "AGENTS.md",
            "--wait-ms",
            "300",
        ]);
        for flag in ["--yes", "--recent", "--create"] {
            assert_eq!(options[flag], "", "{flag}");
        }
        for (key, value) in [
            ("--event", "e"),
            ("--before", "b"),
            ("--keep-days", "7"),
            ("--month", "2026-11"),
            ("--format", "cursor"),
            ("--file", "AGENTS.md"),
            ("--wait-ms", "300"),
        ] {
            assert_eq!(options[key], value, "{key}");
        }
    }
}

#[cfg(test)]
#[path = "../../tests/properties/landing_cli.rs"]
mod landing_properties;

#[cfg(test)]
#[path = "../../tests/properties/hosts_cli.rs"]
mod properties;
