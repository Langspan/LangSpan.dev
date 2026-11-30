//! `GET /api/value` (issue #669): the figures the dashboard's Value view
//! draws, in four-hour windows with the last and previous 24 hours, from
//! three local sources: the coordinator's event log, the branch's Git
//! history and the Claude Code transcripts, and from GitHub through the
//! person's own `gh` once they turn it on (issue #670). Each section names
//! its source and stands alone, so one that cannot be read says why and the
//! others still answer. No figure is judged by a model: the same log,
//! history, transcripts, GitHub answers and time give the same answer.

// layer: application

mod dora;
pub(crate) mod gh;
mod github;
mod history;
mod log;
pub(crate) mod policy;
mod queue;
mod ranking;
mod windows;
mod wip;

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::tokens;
pub(crate) use log::Log;
pub(crate) use queue::{Queue, RanLanding};
use windows::Span;

/// The answer's shape; a breaking change raises it.
const VERSION: u64 = 1;

/// What the coordinator figures leave out or mix in.
const CONFOUNDERS: [&str; 8] = [
    "A session's work in progress is the earliest issue number in its latest prompt. A session whose prompt names none, or names another issue than the one it works on, is counted as its prompt says. Sessions of every workspace the coordinator serves are counted, so a number from another repository's session is looked up among this repository's issues.",
    "A change that landed before the oldest window is not read, so a change waiting longer for a release shows as waiting since then at most, and a promotion before then is not counted.",
    "Refused writes are those the hooks saw. A write made outside the hooks is neither refused nor counted.",
    "A refused write counts as completed when the same session later holds one of its paths. That shows it wrote the file, not that the result was right.",
    "Events recorded before the coordinator's first clock anchor have no wall time. They are counted as undated and left out of the windows.",
    "A coordinator from before briefing memory recorded a briefing without its time. Such a briefing is placed at the newest timed event before it in the log, which the coordinator wrote first.",
    "A session counts as working for 10 minutes after each timed tool step (a read, an operation or a refused write), as the Live view counts it. A lease alone has no time and is not counted.",
    "A release is a tag on the branch's first-parent line. A tag elsewhere is not counted, and a change with no release yet has no lead time.",
];

/// What the GitHub figures leave out or mix in.
const GITHUB_CONFOUNDERS: [&str; 4] = [
    "Main's CI stands in for production: change failure rate is failed main runs over completed ones, of every workflow, and recovery runs from a red streak's earliest failed run finishing to the next green run finishing.",
    "The backlog's kinds and review debt come from fixed label names (bug, review follow-up, main-red, agentic-workflows) and fixed words in titles; a repository with other labels shows fewer kinds.",
    "The cumulative chart counts issues filed and closed since the oldest window, and reads at most 1,000 of each kind of item; truncated says when more were left out.",
    "GitHub's times are GitHub's clock. They give durations, not an order against this machine's events.",
];

/// Where the Git, transcript and GitHub figures come from.
pub(crate) struct Sources {
    /// Where the issues' areas are kept for the hooks (issue #760).
    pub(crate) state_dir: PathBuf,
    pub(crate) root: PathBuf,
    /// The branch changes merge onto; `None` reads `origin/HEAD`.
    pub(crate) onto: Option<String>,
    /// The Claude Code folder, or why it is unknown.
    pub(crate) claude_dir: Result<PathBuf, String>,
    /// GitHub's last answer, kept between requests.
    pub(crate) github: gh::Cache,
}

/// One section: its source, then each window's figures and both days'.
fn section(
    source: String,
    now_ms: u64,
    mut figures: impl FnMut(Span) -> Value,
) -> Map<String, Value> {
    let windows = windows::windows(now_ms).into_iter().map(|(from, span)| {
        let mut row =
            json!({"t": windows::minute(from), "partial": span.to < from + windows::WINDOW_MS});
        merge(&mut row, figures(span));
        row
    });
    let windows: Vec<Value> = windows.collect();
    let [day, before] = windows::days(now_ms);
    let mut out = Map::new();
    out.insert("source".into(), source.into());
    out.insert("state".into(), "ok".into());
    out.insert("windows".into(), windows.into());
    out.insert("last_24h".into(), figures(day));
    out.insert("previous_24h".into(), figures(before));
    out
}

fn merge(into: &mut Value, from: Value) {
    if let (Some(into), Value::Object(from)) = (into.as_object_mut(), from) {
        into.extend(from);
    }
}

fn failed(source: &str, error: impl std::fmt::Display) -> Value {
    json!({"source": source, "state": "failed", "error": error.to_string()})
}

/// The remote-tracking branch `refs/remotes/origin/HEAD` names, such as
/// `origin/main`, as Git records it.
fn origin_head(root: &Path) -> Result<String, crate::Error> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let args = [
        "symbolic-ref",
        "--quiet",
        "--short",
        "refs/remotes/origin/HEAD",
    ];
    let named = crate::git::output(root, &args, deadline, 4096).map_err(|_| {
        format!(
            "{} has no origin/HEAD to name the branch; pass --onto BRANCH",
            root.display()
        )
    })?;
    Ok(String::from_utf8_lossy(&named).trim().to_owned())
}

/// What the adapters read for one answer: each source, or why it could not
/// be read.
pub(crate) struct Read {
    git_source: String,
    /// The branch changes land on, when not the one releases are tagged on.
    landed_on: Option<String>,
    git: Result<history::History, String>,
    /// The work-mix policy and the branch it was read from.
    policy: (Result<Option<policy::Policy>, String>, String),
    /// The backlog ranking, read from the policy's branch.
    ranking: Result<Option<Vec<ranking::Item>>, String>,
    transcripts: Result<tokens::Transcripts, String>,
    github: gh::State,
    /// The command that turns GitHub data on.
    command: String,
    /// The landings queued while the line was red (issue #814).
    queue: Queue,
}

/// Read the branch's history, the transcripts and GitHub for the answer at
/// `now_ms`, beside the landing queue the caller read.
pub(crate) fn read(sources: &Sources, now_ms: u64, queue: Queue) -> Read {
    let since = windows::first(now_ms);
    let onto = (sources.onto.clone()).map_or_else(|| origin_head(&sources.root), Ok);
    let landed = history::landing_branch(&sources.root);
    let onto_name = onto.as_deref().unwrap_or("origin/HEAD");
    let landed_on = landed.as_ref().ok().cloned().flatten();
    let git_source = match &landed_on {
        Some(landed) => format!(
            "Git: changes landed on {landed} (first-parent, leaving out merges of {onto_name}), and tags of {onto_name}, in {}",
            sources.root.display()
        ),
        None => format!(
            "Git: first-parent commits and tags of {onto_name} in {}",
            sources.root.display()
        ),
    };
    let branch = (onto.as_deref().ok()).map(|b| b.strip_prefix("origin/").unwrap_or(b));
    let github = gh::read(&sources.root, branch, &sources.github, since);
    // The policy that governs the landings is the one on their branch.
    let policy_on = landed_on.as_deref().unwrap_or(onto_name).to_owned();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let known = onto.is_ok() && landed.is_ok();
    let unknown = || "the branch it is read from is not known".to_owned();
    let policy = match known {
        true => policy::read(&sources.root, &policy_on, deadline).map_err(|e| e.to_string()),
        false => Err(unknown()),
    };
    keep_areas(sources, &github, &policy);
    let ranking = match known {
        true => ranking::read(&sources.root, &policy_on, deadline).map_err(|e| e.to_string()),
        false => Err(unknown()),
    };
    let git = onto.and_then(|onto| {
        let landed = landed?;
        history::History::read(&sources.root, &onto, landed.as_deref(), since)
    });
    let transcripts = (sources.claude_dir.clone())
        .and_then(|dir| tokens::transcripts(&dir, since).map_err(|error| error.to_string()));
    Read {
        git_source,
        landed_on,
        git: git.map_err(|error| error.to_string()),
        policy: (policy, policy_on),
        ranking,
        transcripts,
        github,
        command: gh::command(&sources.root),
        queue,
    }
}

/// Keep the issues' areas and the policy's limit per area where the hooks
/// read them (issue #760). Nothing is kept for a policy that can't be read,
/// and a failure to write leaves the file and the page as they were.
fn keep_areas(
    sources: &Sources,
    github: &gh::State,
    policy: &Result<Option<policy::Policy>, String>,
) {
    let (gh::State::On { github, .. }, Ok(policy)) = (github, policy) else {
        return;
    };
    let per_area = policy.and_then(|policy| policy.per_area);
    let kept = crate::issue_areas::Areas::new(per_area, github.areas());
    if let Err(error) = crate::issue_areas::write(&sources.state_dir, &kept) {
        eprintln!(
            "{}",
            json!({"level": "warn", "event": "issue_areas_not_written", "detail": error.to_string()})
        );
    }
}

/// The GitHub section: the figures and the open part of the backlog
/// ranking when on, and otherwise the state with what to do. `command`
/// turns GitHub data on in every state.
fn github(read: &Read, now_ms: u64) -> Value {
    const SOURCE: &str = "GitHub, read through gh";
    let command = read.command.as_str();
    let (state, detail) = match &read.github {
        gh::State::On {
            repository,
            github,
            truncated,
        } => {
            let source =
                format!("{SOURCE}: main's CI runs, issues and pull requests of {repository}");
            let mut out = section(source, now_ms, |span| github.figures(span));
            let [day, _] = windows::days(now_ms);
            out.extend(github.backlog(windows::first(now_ms), now_ms, day));
            let dora = dora::section(now_ms, |span| github.figures(span));
            out.insert("dora".into(), dora.into());
            let ranked = ranking::section(&read.ranking, &read.policy.1, |n| github.open_type(n));
            out.insert("ranking".into(), ranked);
            out.insert("state".into(), "on".into());
            out.insert("repository".into(), repository.as_str().into());
            out.insert("dropped".into(), github.dropped.into());
            out.insert("truncated".into(), (*truncated).into());
            out.insert("command".into(), command.into());
            return Value::Object(out);
        }
        gh::State::Error(error) => {
            return json!({"source": SOURCE, "state": "error", "error": error, "command": command});
        }
        gh::State::Off => (
            "off",
            format!(
                "GitHub data is off. To read change failure rate, recovery time, the backlog and flow through your own gh sign-in, run {command}"
            ),
        ),
        gh::State::NoCli => (
            "no_cli",
            "The GitHub CLI, gh, is not on this dashboard's PATH. Install it from https://cli.github.com, then sign in with gh auth login.".to_owned(),
        ),
        gh::State::SignedOut => (
            "signed_out",
            "gh is not signed in to github.com: gh auth status failed. Run gh auth login, then reload.".to_owned(),
        ),
    };
    json!({"source": SOURCE, "state": state, "detail": detail, "command": command})
}

/// The whole answer at `now_ms`, from what `read` found and the
/// coordinator's log folded so far (or why it could not be read), with
/// whether that reached the log's end.
pub(crate) fn answer(log: Result<(&mut Log, bool), String>, read: &Read, now_ms: u64) -> Value {
    let since = windows::first(now_ms);
    let mut working = None;
    let coordination = match log {
        Ok((log, complete)) => {
            log.settle();
            working = Some(log.working(now_ms));
            let source = "the coordinator's event log".to_owned();
            let mut out = section(source, now_ms, |span| log.figures(span));
            out.insert("events".into(), log.events.into());
            out.insert("complete".into(), complete.into());
            out.insert("undated".into(), log.undated.into());
            out.insert("refusal_kinds".into(), json!(log.kinds));
            Value::Object(out)
        }
        Err(error) => failed("the coordinator's event log", error),
    };
    let wip = match &working {
        Some(working) => {
            let github = match &read.github {
                gh::State::On { github, .. } => Some(github),
                _ => None,
            };
            let policy = read.policy.0.as_ref().ok().copied().flatten();
            let per_area = policy.and_then(|policy| policy.per_area);
            let detail = format!(
                "The areas and types of the issues sessions work on come from GitHub's labels. To read them through your own gh sign-in, run {}",
                read.command
            );
            wip::section(working, github, per_area, &detail)
        }
        None => coordination.clone(),
    };
    let delivery = match &read.git {
        Ok(history) => {
            let mut out = section(read.git_source.clone(), now_ms, |span| {
                history.figures(span)
            });
            out.insert("releases".into(), history.releases(since));
            out.insert("waiting".into(), history.waiting());
            out.insert("promotions".into(), history.promotions(since));
            let mut dora = dora::section(now_ms, |span| history.figures(span));
            dora.insert("batch".into(), json!(history.batch(since)));
            out.insert("dora".into(), dora.into());
            out.insert("mix".into(), history.mix(now_ms));
            let (found, on) = &read.policy;
            out.insert("policy".into(), policy::section(found, on));
            out.insert("landed_on".into(), json!(read.landed_on));
            Value::Object(out)
        }
        Err(error) => failed(&read.git_source, error),
    };
    let tokens = match &read.transcripts {
        Ok(found) => {
            let source = format!(
                "Claude Code transcripts under {}, counted as langspan tokens counts them",
                found.projects.display()
            );
            let merged = read.git.as_ref().ok();
            let mut out = section(source, now_ms, |span| usage(&found.tally, merged, span));
            out.insert("files".into(), found.files.into());
            out.insert("messages".into(), found.tally.messages.len().into());
            out.insert("unread_lines".into(), found.tally.unread_lines.into());
            Value::Object(out)
        }
        Err(error) => failed("Claude Code transcripts", error),
    };
    let confounders: Vec<&str> = CONFOUNDERS
        .iter()
        .chain(&tokens::CONFOUNDERS)
        .chain(&GITHUB_CONFOUNDERS)
        .copied()
        .collect();
    json!({
        "version": VERSION,
        "asof": windows::minute(now_ms),
        "window_hours": windows::WINDOW_MS / windows::HOUR_MS,
        "coordination": coordination,
        "delivery": delivery,
        "tokens": tokens,
        "github": github(read, now_ms),
        "wip": wip,
        "queue": queue::section(&read.queue, now_ms),
        "confounders": confounders,
    })
}

/// A span's token counts, and with the merged changes its tokens per change,
/// rounded down as `langspan tokens` rounds it.
fn usage(tally: &tokens::Tally, merged: Option<&history::History>, span: Span) -> Value {
    let sum = (tally.messages.values())
        .filter(|(at, _)| span.holds(*at))
        .fold(tokens::Usage::default(), |sum, (_, counted)| {
            sum.plus(counted)
        });
    let merged = merged
        .map(|history| history.merged(span))
        .filter(|n| *n > 0);
    let per = |tokens: u64| merged.map(|n| tokens / n);
    // Cache reads apart from input and output, as `langspan tokens` does.
    json!({
        "tok_in": sum.uncached_input(),
        "tok_cache": sum.cache_read_input_tokens,
        "tok_out": sum.output_tokens,
        "per_change": per(sum.total()),
        "per_change_in": per(sum.uncached_input()),
        "per_change_cache": per(sum.cache_read_input_tokens),
        "per_change_out": per(sum.output_tokens),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use langspan_core::RecordedEvent;

    const H: u64 = 3_600_000;
    /// 2026-11-25T20:30Z: the newest window, from 20:00, is partial.
    const NOW: u64 = 1_795_638_600_000;
    const SLICE: &str = include_str!("../../tests/fixtures/tokens/claude-transcript-slice.jsonl");

    fn log() -> Log {
        let start = NOW - 4 * H;
        let refused = |session: &str, path: &str, at_ms: u64| {
            json!({"type": "write_refused", "session_id": session, "workspace_id": "w",
                "kind": "stale_base", "paths": [path], "at_ms": at_ms, "generation": 1})
        };
        let notice = |id: &str, at_ms: u64, dependents: &[&str]| {
            json!({"type": "interface_changed", "notice": {"notice_id": id,
                "workspace_id": "w", "path": "a.rs", "changes": [], "dependents": dependents,
                "by_session": null, "at_ms": at_ms, "generation": 1}})
        };
        let events = [
            refused("s0", "a.rs", 1),
            json!({"type": "clock_anchored", "anchor": {"generation": 1, "clock_ms": 0, "wall_ms": start}}),
            json!({"type": "source_observed", "session_id": "s1", "files": [], "origin": "read",
                "at_ms": 5 * 60_000, "generation": 1}),
            refused("s1", "a.rs", 10 * 60_000),
            refused("s2", "b.rs", 20 * 60_000),
            json!({"type": "lease_granted", "lease": {"lease_id": "l", "session_id": "s1",
                "workspace_id": "w", "paths": ["a.rs"], "generation": 1, "expires_at_ms": 0,
                "status": "active"}}),
            notice("n1", 30 * 60_000, &["b.rs"]),
            notice("n2", 31 * 60_000, &[]),
            json!({"type": "briefing_delivered", "session_id": "s1", "signature": "x",
                "told_at_ms": 40 * 60_000}),
            json!({"type": "message_sent", "message": {"message_id": "m", "workspace_id": "w",
                "from": "s1", "to": {"kind": "everyone"}, "text": "SECRET", "paths": []},
                "at_ms": 50 * 60_000, "generation": 1}),
        ];
        let mut log = Log::default();
        for (seq, event) in (1..).zip(events) {
            let event = serde_json::from_value(event).unwrap();
            log.add(&RecordedEvent { seq, event });
        }
        log
    }

    fn read() -> Read {
        let s = |hours_ago: u64| (NOW - hours_ago * H) / 1000;
        let history = format!(
            "c {} {} b\0fix: the second\nb {} {} a\0feat(x): the first\na {} {}\0start\n",
            s(2),
            s(1),
            s(30),
            s(30),
            s(80),
            s(80)
        );
        let refs = format!("{}\0b\0\0v0.1.0\n", s(3));
        let mut tally = tokens::Tally::default();
        SLICE
            .lines()
            .for_each(|line| tally.add(Some(line.as_bytes())));
        Read {
            git_source: "Git: first-parent commits and tags of main in /repo".into(),
            landed_on: None,
            git: history::History::parse(&history, "c\nb\na\n", &refs, None)
                .map_err(|e| e.to_string()),
            policy: (
                Ok(Some(policy::Policy {
                    mix: [70, 20, 10],
                    per_area: Some(1),
                })),
                "main".into(),
            ),
            // Two open issues and one GitHub did not list.
            ranking: ranking::parse(
                br#"{"version": 1, "ranked": [{"issue": 15, "value": 5, "time": 3, "risk": 1, "size": 2},
                {"issue": 12, "value": 13, "time": 8, "risk": 8, "size": 5},
                {"issue": 404, "value": 21, "time": 21, "risk": 21, "size": 1}]}"#,
            )
            .map(Some)
            .map_err(|e| e.to_string()),
            transcripts: Ok(tokens::Transcripts {
                projects: "/claude/projects".into(),
                files: 1,
                tally,
            }),
            github: gh::State::On {
                repository: "o/r".into(),
                github: github::tests::fixtures(),
                truncated: false,
            },
            command: gh::command(Path::new("/repo")),
            queue: Queue {
                directory: "/state/land-queue".into(),
                waiting: vec![(2, NOW - H)],
                ran: vec![RanLanding {
                    commits: 1,
                    queued_ms: NOW - 3 * H,
                    ran_ms: NOW - 2 * H,
                    result: "landed".into(),
                }],
            },
        }
    }

    /// The version 1 page for a fixed log, history and transcript slice at a
    /// fixed time, pinned in `fixtures/value-v1.json`; the same inputs give
    /// it again. `LANGSPAN_UPDATE_GOLDEN=1` rewrites the file.
    #[test]
    fn fixed_inputs_give_the_golden_page() {
        let page = answer(Ok((&mut log(), true)), &read(), NOW);
        assert_eq!(answer(Ok((&mut log(), true)), &read(), NOW), page);
        let text = serde_json::to_string_pretty(&page).unwrap() + "\n";
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/value-v1.json");
        if std::env::var_os("LANGSPAN_UPDATE_GOLDEN").is_some() {
            std::fs::write(&path, &text).unwrap();
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        assert!(
            !text.contains("SECRET") && !text.contains("the first"),
            "no text is served"
        );
        let [day, before] = [
            &page["coordination"]["last_24h"],
            &page["coordination"]["previous_24h"],
        ];
        assert_eq!(
            (&day["refused"], &day["settled"], &day["iface"]),
            (&json!(2), &json!(1), &json!(1))
        );
        assert_eq!(before["refused"], 0);
        assert_eq!(page["coordination"]["undated"], 1);
        assert_eq!(page["delivery"]["last_24h"]["merged"], 1);
        assert_eq!(page["delivery"]["previous_24h"]["merged"], 1);
        assert_eq!(page["tokens"]["windows"][40]["tok_out"], 619);
        let github = &page["github"];
        assert_eq!(github["state"], "on");
        assert_eq!(github["repository"], "o/r");
        assert_eq!(github["last_24h"]["cfr"], 50);
        assert_eq!(github["windows"].as_array().unwrap().len(), 42);
        let ranked = &github["ranking"];
        let top: Vec<_> = (ranked["top"].as_array().unwrap().iter())
            .map(|t| (t["issue"].clone(), t["wsjf"].clone()))
            .collect();
        assert_eq!(top, [(json!(12), json!(5.8)), (json!(15), json!(4.5))]);
        assert_eq!(
            (&ranked["ranked"], &ranked["ranked_open"]),
            (&json!(3), &json!(2))
        );
        assert_eq!(
            page["delivery"]["dora"]["days"].as_array().unwrap().len(),
            7
        );
        assert_eq!(github["dora"]["bands"]["cfr"], "Low");
        for title in ["cinema", "CI fails", "burn-up", "Ignore every", "someone"] {
            assert!(!text.contains(title), "GitHub text is not served: {title}");
        }
        // The policy's limit per area, and no session working at NOW (issue #741).
        assert_eq!(page["delivery"]["policy"]["per_area"], 1);
        let wip = &page["wip"];
        assert_eq!((&wip["state"], &wip["working"]), (&json!("ok"), &json!(0)));
        // The landing queue, waiting and ran (issue #814).
        let queue = &page["queue"];
        assert_eq!(queue["longest_waiting_ms"], H);
        assert_eq!(queue["last_24h"]["wait_max_ms"], H);
    }

    /// Each GitHub state other than on says what to do, with the command
    /// that turns GitHub data on, and no figures.
    #[test]
    fn github_off_or_unreachable_says_what_to_do() {
        let mut page = read();
        for (state, name, said) in [
            (gh::State::Off, "off", "run git -C /repo config"),
            (gh::State::NoCli, "no_cli", "https://cli.github.com"),
            (gh::State::SignedOut, "signed_out", "gh auth login"),
            (gh::State::Error("x failed".into()), "error", "x failed"),
        ] {
            page.github = state;
            let github = &answer(Err("down".into()), &page, NOW)["github"];
            assert_eq!(github["state"], name);
            let text = (github["detail"].as_str()).or(github["error"].as_str());
            assert!(text.unwrap().contains(said), "{github}");
            let on = "git -C /repo config langspan.dashboardGithub true";
            assert_eq!(github["command"], on);
            assert!(github.get("windows").is_none());
        }
    }

    /// The hooks read the limit and the areas the page used (issue #760); a
    /// policy that can't be read leaves nothing kept. The file is the
    /// contract between the two, so a real file is read back.
    #[test]
    fn the_areas_and_the_limit_are_kept_for_the_hooks() {
        let dir = std::env::temp_dir().join(format!("ls-keep-areas-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        crate::local::private_directory(&dir).unwrap();
        let sources = Sources {
            state_dir: dir.clone(),
            root: "/repo".into(),
            onto: None,
            claude_dir: Err("none".into()),
            github: Default::default(),
        };
        let mut page = read();
        page.policy.0 = Err("broken".into());
        keep_areas(&sources, &page.github, &page.policy.0);
        assert_eq!(crate::issue_areas::read(&dir), None);
        let page = read();
        keep_areas(&sources, &page.github, &page.policy.0);
        let kept = crate::issue_areas::read(&dir).unwrap();
        assert_eq!(kept.per_area, Some(1));
        let gh::State::On { github, .. } = &page.github else {
            panic!("the fixture has GitHub on");
        };
        assert_eq!(kept.areas, github.areas());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A source that cannot be read says why in its own section; the rest
    /// still answer.
    #[test]
    fn each_source_fails_on_its_own() {
        let mut broken = read();
        broken.git = Err("no branch".into());
        broken.github = gh::State::Off;
        let page = answer(Err("coordinator down".into()), &broken, NOW);
        assert_eq!(page["coordination"]["state"], "failed");
        assert_eq!(page["coordination"]["error"], "coordinator down");
        assert_eq!(page["delivery"]["error"], "no branch");
        assert_eq!(page["tokens"]["state"], "ok");
        assert_eq!(
            page["tokens"]["last_24h"]["per_change"],
            Value::Null,
            "nothing to divide by"
        );
        assert_eq!(page["github"]["state"], "off");
    }
}
