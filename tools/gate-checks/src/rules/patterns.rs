use crate::py::{self, Re};
use crate::ratchets::Counts;
use crate::source::Source;
use crate::ws::Workspace;
use crate::{re, re_at};

pub const PROCESS: &str = "Use the process adapter for the child's lifecycle (crate::process::bounded for short commands, crate::process::group for long-running agents, crate::process::terminal for one that takes over the terminal)";
pub const CLOCK: &str = "Use Instant or crate::time::clock::now_ms for deadlines, and crate::store::wall_now_ms for ages shown to people";
const SLEEP_PATH: &str = r"\b(?:thread|tokio\s*::\s*time)\s*::\s*sleep";

struct Pattern {
    what: &'static str,
    owners: &'static [&'static str],
    banned: Option<&'static str>,
}

const PATTERNS: [Pattern; 9] = [
    Pattern {
        what: "process",
        owners: &[
            "src/process/bounded.rs",
            "src/process/git.rs",
            "src/process/group.rs",
            "src/process/terminal.rs",
        ],
        banned: None,
    },
    Pattern {
        what: "sleep",
        owners: &["src/time/pause.rs"],
        banned: None,
    },
    Pattern {
        what: "clock",
        owners: &["src/store.rs"],
        banned: None,
    },
    Pattern {
        what: "git",
        owners: &["src/git.rs", "src/ownership/head_files.rs"],
        banned: Some("start git through crate::git for a caller-owned deadline and bounded output"),
    },
    Pattern {
        what: "commit as the agent",
        owners: &[
            "src/git.rs",
            "src/git/agents.rs",
            "src/process/bounded.rs",
            "src/ownership/commit_mine.rs",
            "src/cli/local.rs",
            "src/mcp/commits.rs",
        ],
        banned: Some(
            "this runs the hooks and programs of the folder it is in. LangSpan runs none in an agent's folder: only `langspan commit --mine`, which the agent runs itself, does. Ask crate::git::agents::of first, as langspan_commit_mine does, and then add the file to this list",
        ),
    },
    Pattern {
        what: "sql",
        owners: &[
            "src/store.rs",
            "src/store/",
            "src/graph.rs",
            "src/graph/compact.rs",
            "src/graph/head.rs",
            "src/graph/query.rs",
            "src/graph/write.rs",
        ],
        banned: Some("use crate::store for persisted state or crate::graph for the source index"),
    },
    Pattern {
        what: "stdout",
        owners: &["src/cli/"],
        banned: Some(
            "write logs to stderr with crate::text::log_line::log_json for a JSON record or log_text for a plain line, and keep stdout for CLI and protocol output under src/cli/",
        ),
    },
    Pattern {
        what: "stderr",
        owners: &["src/cli/"],
        banned: Some(
            "write logs with crate::text::log_line::log_json or log_text, which write a whole line at once",
        ),
    },
    Pattern {
        what: "network",
        owners: &[],
        banned: Some(
            "LangSpan opens no network socket: serve the owner-only endpoint (src/daemon/endpoint.rs) and make no network call",
        ),
    },
];

fn sqlite_execute(text: &str) -> bool {
    let (mut depth, mut commas) = (0i64, 0);
    for m in py::finds(re!(r"[\]\[(){},]"), text, 0) {
        let token = &m[0];
        if token == ")" && depth == 0 {
            break;
        }
        if token == "," && depth == 0 {
            commas += 1;
            if commas == 3 {
                return false;
            }
        } else if "([{".contains(token) {
            depth += 1;
        } else if ")]}".contains(token) {
            depth -= 1;
        }
    }
    true
}

fn lines(re: &Re, text: &str) -> Vec<usize> {
    let starts = py::finds(re, text, 0);
    starts
        .iter()
        .map(|m| py::count_nl(text, m.get_match().start()) + 1)
        .collect()
}

fn command_lines(source: &Source, git: bool) -> Vec<usize> {
    let mut names = vec!["Command".to_string()];
    names.extend(git.then(|| "Path".to_string()));
    let renamed = py::finds(re!(r"\bCommand\s+as\s+(\w+)"), &source.text, 0);
    names.extend(renamed.iter().map(|m| m[1].to_string()));
    let constructor = py::compile(&format!(r"\b(?:{})\s*::\s*new\s*\(", names.join("|")));
    source.api_lines(&constructor, |_, rest| {
        re_at!(r"\s*\x02\s*[,)]").is_match(rest) == git
    })
}

fn sleep_lines(source: &Source) -> Vec<usize> {
    let import = re!(&format!(
        r"\buse\s+(?:std\s*::\s*)?{SLEEP_PATH}(?:\s+as\s+(\w+))?\s*;"
    ));
    let mut names = vec![SLEEP_PATH.to_string()];
    for m in py::finds(import, &source.text, 0) {
        names.push(format!(r"\b{}", m.get(1).map_or("sleep", |g| g.as_str())));
    }
    source.api_lines(
        &py::compile(&format!(r"(?:{})\s*\(", names.join("|"))),
        |_, _| true,
    )
}

fn found(what: &str, source: &Source) -> Vec<usize> {
    match what {
        "process" => command_lines(source, false),
        "git" => [
            command_lines(source, true),
            lines(re!(r"\bgit\s*::\s*command\s*\("), &source.text),
            source.api_lines(re!(r"\brun_(?:program|to_stderr)\s*\("), |_, rest| {
                re_at!(r"\s*\x02").is_match(rest)
            }),
        ]
        .concat(),
        "commit as the agent" => lines(
            re!(r"\b(?:run_hook|run_hook_executable|run_as_the_agent|commit_mine)\s*\("),
            &source.text,
        ),
        "sleep" => sleep_lines(source),
        "sql" => source.api_lines(
            re!(r"\brusqlite\b|\.\s*(execute|execute_batch|prepare|prepare_cached|query_row)\s*\("),
            |method, rest| method != "execute" || sqlite_execute(rest),
        ),
        "clock" => lines(re!(r"\bSystemTime\s*::\s*now\s*\("), &source.text),
        "stdout" => lines(
            re!(r"\b(?:print|println)\s*!|\bstdout\s*\(\s*\)"),
            &source.text,
        ),
        "stderr" => lines(re!(r"\beprint(?:ln)?\s*!"), &source.text),
        _ => lines(
            re!(r"\b(?:TcpListener|TcpStream|UdpSocket|ToSocketAddrs)\b"),
            &source.text,
        ),
    }
}

pub fn count(ws: &Workspace, counts: &mut Counts) -> Vec<String> {
    let mut refused = Vec::new();
    for (path, source) in ws.iter() {
        for Pattern {
            what,
            owners,
            banned,
        } in &PATTERNS
        {
            let owned =
                |owner: &&str| path == owner || owner.ends_with('/') && path.starts_with(owner);
            if owners.iter().any(owned) {
                continue;
            }
            let lines = found(what, source);
            let Some(instead) = banned else {
                counts.add(what, ws.crate_of(path), path, &lines);
                continue;
            };
            let direct = lines
                .iter()
                .map(|line| format!("{path}:{line}: direct {what} outside its owner: {instead}"));
            refused.extend(direct);
        }
    }
    refused
}
