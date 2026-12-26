use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Running {
    Ended,
    Launcher,
    Writing,
}

const VERIFIED: [&str; 2] = ["claude-code.", "antigravity."];

const MIN_KEY: usize = 12;

fn command_key(command: &str) -> Option<&str> {
    let end = command
        .find(|c: char| !(c == ' ' || c.is_ascii_graphic()) || matches!(c, '\'' | '"' | '\\' | '['))
        .unwrap_or(command.len());
    let key = command.get(..end)?.trim_end();
    (key.len() >= MIN_KEY).then_some(key)
}

pub(crate) fn classify(
    run: &super::Record,
    table: &[(u32, u32, String)],
    agents: &BTreeSet<u32>,
) -> Running {
    if run.process_unseen || !VERIFIED.iter().any(|host| run.session_id.starts_with(host)) {
        return Running::Writing;
    }
    let Some(key) = run.command.as_deref().and_then(command_key) else {
        return Running::Writing;
    };
    let mut frontier: Vec<u32> = table
        .iter()
        .filter(|(_, _, args)| args.contains(key))
        .map(|(pid, _, _)| *pid)
        .collect();
    if frontier.is_empty() {
        return Running::Ended;
    }
    let mut children: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for (pid, parent, _) in table {
        children.entry(*parent).or_default().push(*pid);
    }
    let mut seen = BTreeSet::new();
    while let Some(pid) = frontier.pop() {
        if !seen.insert(pid) {
            continue;
        }
        if agents.contains(&pid) {
            return Running::Launcher;
        }
        frontier.extend(children.get(&pid).into_iter().flatten());
    }
    Running::Writing
}

fn ended_dir(state_dir: &Path) -> PathBuf {
    super::records(state_dir).join("ended")
}

pub(crate) fn ended_by(state_dir: &Path, operation_id: &str) -> Option<u64> {
    fs::read_to_string(ended_dir(state_dir).join(operation_id))
        .ok()?
        .trim()
        .parse()
        .ok()
}

pub(crate) fn note_ended(state_dir: &Path, operation_id: &str, now: u64) {
    if ended_by(state_dir, operation_id).is_some() {
        return;
    }
    let directory = ended_dir(state_dir);
    if crate::fs::local::private_directory(&directory).is_err() {
        return;
    }
    if let Ok(entries) = fs::read_dir(&directory) {
        for entry in entries.filter_map(Result::ok).take(super::MAX_RECORDS) {
            let old = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|m| m.elapsed().ok())
                .is_some_and(|age| age.as_millis() as u64 > super::DAY_MS);
            if old {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    let _ = crate::fs::local::replace_file(
        &directory.join(operation_id),
        now.to_string().as_bytes(),
        true,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(session: &str, command: &str) -> super::super::Record {
        let mut record: super::super::Record = serde_json::from_value(serde_json::json!({
            "session_id": session, "workspace": "/w", "started_ms": 1, "started_clock_ms": 1,
            "admitted": false, "before": {"Err": "x"}, "finished_ms": null,
            "changed": null, "named": [], "background": true,
        }))
        .unwrap();
        record.command = Some(command.into());
        record
    }

    #[test]
    fn the_key_stops_where_a_record_or_host_may_have_changed_the_text() {
        assert_eq!(
            command_key("python3 tools/x.py --out a.glb"),
            Some("python3 tools/x.py --out a.glb")
        );
        assert_eq!(
            command_key("agy -p \"$(cat brief.md)\" --model m"),
            None,
            "\"agy -p\" is too short"
        );
        assert_eq!(
            command_key("cd /repo && echo 'quoted'"),
            Some("cd /repo && echo")
        );
        assert_eq!(
            command_key("curl -H token [redacted] https://x"),
            Some("curl -H token")
        );
        assert_eq!(
            command_key("ls -la\nrm x"),
            None,
            "too short before the newline"
        );
        assert_eq!(command_key("café-script --run now"), None);
    }

    #[test]
    fn a_run_is_ended_alive_or_a_launcher_by_the_live_processes() {
        let launch = record("claude-code.lead", "cd /repo && agy -p brief --model m");
        let mut unseen = launch.clone();
        unseen.process_unseen = true;
        assert_eq!(
            classify(&unseen, &[], &BTreeSet::new()),
            Running::Writing,
            "a host whose shell does not show the command"
        );
        let shell = (
            10,
            1,
            "/bin/zsh -c source s.sh && eval 'cd /repo && agy -p brief --model m'".to_owned(),
        );
        let agy = (11, 10, "agy -p brief --model m".to_owned());
        let worker = (12, 11, "antigravity -p brief".to_owned());
        let table = [shell, agy, worker.clone()];
        let none = BTreeSet::new();
        assert_eq!(classify(&launch, &table, &none), Running::Writing);
        assert_eq!(
            classify(&launch, &table, &BTreeSet::from([12])),
            Running::Launcher
        );
        assert_eq!(
            classify(&launch, &table, &BTreeSet::from([99])),
            Running::Writing
        );
        assert_eq!(
            classify(&launch, std::slice::from_ref(&worker), &none),
            Running::Ended
        );
        let codex = record("codex.lead", "cd /repo && agy -p brief --model m");
        assert_eq!(
            classify(&codex, &[], &none),
            Running::Writing,
            "unverified host"
        );
        let short = record("claude-code.lead", "ls -la");
        assert_eq!(
            classify(&short, &[], &none),
            Running::Writing,
            "no usable key"
        );
    }
}
