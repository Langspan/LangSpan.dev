use super::*;
use langspan_core::{SwarmReservation, SwarmWaitingMember};

#[derive(Default)]
struct IgnoreCheck {
    ignored: Vec<String>,
    unchecked: Vec<String>,
}

pub(in crate::hook) fn git_ignored(
    root: &Path,
    keys: &[String],
    deadline: Instant,
) -> (Option<Vec<String>>, Vec<String>) {
    let swarm = swarm_id();
    if swarm.is_none()
        || keys.is_empty()
        || swarm == std::env::var("LANGSPAN_SWARM_WORKING_LEAD").ok()
    {
        return (None, Vec::new());
    }
    let check = check_ignored(root, keys, deadline);
    (Some(check.ignored), check.unchecked)
}

fn check_ignored(root: &Path, keys: &[String], deadline: Instant) -> IgnoreCheck {
    let mut check = IgnoreCheck::default();
    let literal: Vec<String> = keys.iter().map(|key| format!("./{key}")).collect();
    let mut args = vec!["-c", "core.quotePath=false", "check-ignore", "--"];
    args.extend(literal.iter().map(String::as_str));
    let one_by_one: Vec<&String> = match git_answer(root, &args, deadline, 1 << 20) {
        Some((_, out)) => {
            let listed = String::from_utf8_lossy(&out);
            let listed: Vec<&str> = listed
                .lines()
                .filter_map(|line| line.strip_prefix("./"))
                .collect();
            check.ignored = keys
                .iter()
                .filter(|key| !git_quotes(key) && listed.contains(&key.as_str()))
                .cloned()
                .collect();
            keys.iter().filter(|key| git_quotes(key)).collect()
        }
        None => keys.iter().collect(),
    };
    for key in one_by_one {
        match ignored_alone(root, key, deadline) {
            Some(true) => check.ignored.push(key.clone()),
            Some(false) => {}
            None => check.unchecked.push(key.clone()),
        }
    }
    check
}

fn git_quotes(path: &str) -> bool {
    path.chars()
        .any(|c| c == '"' || c == '\\' || c.is_control())
}

fn ignored_alone(root: &Path, key: &str, deadline: Instant) -> Option<bool> {
    let literal = format!("./{key}");
    let args = ["check-ignore", "--quiet", "--", &literal];
    git_answer(root, &args, deadline, 1 << 10).map(|(ignored, _)| ignored)
}

fn git_answer(
    root: &Path,
    args: &[&str],
    deadline: Instant,
    limit: usize,
) -> Option<(bool, Vec<u8>)> {
    let (status, out, errors) =
        crate::git::run_with_errors(root, args, &[], deadline, limit).ok()?;
    match status.code() {
        Some(code @ (0 | 1)) if errors.is_empty() => Some((code == 0, out)),
        _ => None,
    }
}

pub(in crate::hook) struct LeadWrite<'a> {
    pub(in crate::hook) swarm_id: &'a str,
    pub(in crate::hook) paths: &'a [String],
    pub(in crate::hook) workers: &'a [SwarmReservation],
    pub(in crate::hook) waits: &'a [SwarmWaitingMember],
    pub(in crate::hook) starting: &'a [SwarmReservation],
    pub(in crate::hook) unchecked: &'a [String],
}

const SHOWN_FILES: usize = 4;

pub(in crate::hook) fn deny_lead(refused: &LeadWrite, workspace: &str, lead: &str) -> Reply {
    let reason = reason(refused, workspace, lead);
    Reply {
        message_output: Vec::new(),
        stdout: json!({
            "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "deny",
                "permissionDecisionReason": reason,
            }
        })
        .to_string(),
        coverage: "denied_lead",
        detail: "a swarm lead's write; refused with workers to hand it to".into(),
    }
}

fn reason(refused: &LeadWrite, workspace: &str, lead: &str) -> String {
    let mut files: Vec<String> = refused
        .paths
        .iter()
        .take(SHOWN_FILES)
        .map(|path| format!("{:?}", clean(path, SUMMARY_LIMIT)))
        .collect();
    if refused.paths.len() > SHOWN_FILES {
        files.push(format!("{} more", refused.paths.len() - SHOWN_FILES));
    }
    let (workspace, lead) = (clean(workspace, 128), clean(lead, 128));
    let mut text = format!(
        "LangSpan swarm lead. You lead swarm {}, so hand this write of {} to a worker instead of making it. ",
        clean(refused.swarm_id, 128),
        truncate(&files.join(", "), REASON_LIMIT / 2),
    );
    let member = |r: &SwarmReservation, state: &str| {
        format!(
            "{} ({}, {state})",
            clean(&r.name, 64),
            clean(&r.session_id, 128)
        )
    };
    if !refused.workers.is_empty() {
        let named: Vec<String> = refused
            .workers
            .iter()
            .map(|r| {
                let wait = refused.waits.iter().find(|w| w.session_id == r.session_id);
                let state = match wait.map(|w| w.kind) {
                    Some(WaitKind::Idle) => "idle",
                    None => "working",
                    Some(_) => "waiting on the owner",
                };
                member(r, state)
            })
            .collect();
        text.push_str(&format!("Workers: {}. ", named.join("; ")));
    }
    if !refused.starting.is_empty() {
        let named: Vec<String> = refused
            .starting
            .iter()
            .map(|r| member(r, "starting"))
            .collect();
        text.push_str(&format!(
            "Starting: {}; message one once it joins. ",
            named.join("; ")
        ));
    }
    match refused.workers.first().or(refused.starting.first()) {
        Some(worker) => text.push_str(&format!(
            "Send the task with `langspan message {workspace} \"TASK\" --to {} --request-id ID` and record it with `langspan task add TITLE --session {lead} --request-id ID`.",
            clean(&worker.session_id, 128)
        )),
        None => text.push_str(&format!(
            "No worker is live. Add one with `langspan swarm add --session {lead} --host claude-code --request-id ID`, then send it the task with `langspan message {workspace} \"TASK\" --to SESSION --request-id ID` once it joins."
        )),
    }
    let unchecked: Vec<String> = refused
        .unchecked
        .iter()
        .filter(|path| refused.paths.contains(path))
        .take(SHOWN_FILES)
        .map(|path| format!("{:?}", clean(path, SUMMARY_LIMIT)))
        .collect();
    if unchecked.is_empty() {
        text.push_str(" A file Git ignores stays yours to write.");
    } else {
        text.push_str(&format!(
            " LangSpan couldn't check whether Git ignores {}, so it counts as kept; a file Git ignores stays yours to write.",
            unchecked.join(", ")
        ));
    }
    text
}
