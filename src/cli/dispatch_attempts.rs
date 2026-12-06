use crate::{
    Error,
    cli::options::no_unused_options,
    dispatch::{
        self,
        failures::{Cause, History, Kind},
    },
};
use std::{collections::BTreeMap, path::Path};

pub fn dispatch_attempt(
    state: &Path,
    rest: &[&str],
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, Error> {
    let (issue, report) = match rest {
        ["retry", issue] => (issue, None),
        ["record-failure", issue, attempt, kind] => {
            let kind = match *kind {
                "deterministic" => Kind::Deterministic,
                "transient" => Kind::Transient,
                _ => return Err("Choose deterministic or transient for the recorded cause.".into()),
            };
            let mut required = |name: &str| {
                options.remove(name).ok_or_else(|| format!("Supply {name} for the failed check."))
            };
            let cause = Cause {
                kind,
                check: required("--check")?,
                tree: required("--tree")?,
                definition: required("--definition")?,
                cause: required("--cause")?,
            };
            (issue, Some((attempt.parse()?, cause)))
        }
        _ => return Err("Supply the issue and attempt for record-failure, or the issue for retry. See langspan --help.".into()),
    };
    no_unused_options(options)?;
    let issue = issue.parse()?;
    let retry = report.is_none();
    History::update(state, issue, report)?;
    if json {
        println!(
            "{}",
            serde_json::json!({"issue": issue, "action": rest.first()})
        );
    } else if retry {
        println!("Dispatch can retry #{issue} on its next eligible pass.");
    } else {
        println!("Recorded the failed attempt for #{issue}.");
    }
    Ok(0)
}

pub fn dispatch_status(state: &Path, on: bool, json: bool) -> Result<u8, Error> {
    let records = dispatch::records(state)?;
    let running = dispatch::running(&records);
    let loop_pid = dispatch::loop_holder(state);
    let history = History::read(state)?;
    let parked = history.parked(&records);
    let transient = history.transient();
    if json {
        #[derive(serde::Serialize)]
        struct Parked<'a> {
            #[serde(flatten)]
            failure: &'a dispatch::failures::Failure,
            next_action: String,
        }
        let parked: Vec<_> = parked
            .into_iter()
            .map(|failure| Parked {
                failure,
                next_action: failure.next_action(),
            })
            .collect();
        println!(
            "{}",
            serde_json::json!({"on": on, "loop": loop_pid, "started": records.len(), "running": running, "parked": parked, "transient_retries": transient})
        );
        return Ok(0);
    }
    println!(
        "Dispatch is {}; {}; {} start(s) recorded",
        if on { "on" } else { "off" },
        loop_pid.map_or("no loop runs".into(), |pid| format!(
            "its loop is process {pid}"
        )),
        records.len()
    );
    for record in running {
        let pid = record.process.as_ref().map_or(0, |p| p.pid);
        println!(
            "Working: #{} ({} {}, attempt {}, process {pid}); output in {}",
            record.issue,
            record.host.program(),
            record.model,
            record.attempt,
            record.log
        );
    }
    for f in parked {
        println!("{}", f.parked_message());
    }
    for f in transient {
        println!(
            "Transient retry #{} after {} failed on attempt {} ({}).",
            f.issue, f.failure.check, f.attempt, f.failure.cause
        );
    }
    Ok(0)
}
