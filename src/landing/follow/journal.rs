use super::*;
use serde_json::{Value, json};

const RETAINED_RUNS: usize = 50;

pub(super) fn record_handoff(dir: &Path) -> Result<(), crate::Error> {
    let lock = local::private_file(&dir.join("handoff.lock"), true)?;
    lock.lock()?;
    start_run(dir, true)?;
    Ok(())
}

fn start_run(dir: &Path, handed_over: bool) -> Result<String, crate::Error> {
    let runs = dir.join("runs");
    local::private_directory(&runs)?;
    let (prefix, state) = if handed_over {
        ("handoff-", "handed_over")
    } else {
        ("", "running")
    };
    let mut previous = Vec::new();
    for entry in std::fs::read_dir(&runs)? {
        let entry = entry?;
        let path = entry.path();
        if let Some(id) = path
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(|s| s.strip_suffix(".json"))
            .and_then(|s| s.strip_prefix(prefix))
            .and_then(|s| s.parse::<u64>().ok())
            && entry.file_type()?.is_file()
        {
            previous.push((id, path));
        }
    }
    let latest = dir.join("state.json");
    if !handed_over && previous.is_empty() && latest.try_exists()? {
        let mut legacy: serde_json::Map<String, Value> = serde_json::from_reader(
            std::io::BufReader::new(local::private_file(&latest, false)?),
        )?;
        legacy.insert("run_id".into(), json!("0"));
        local::replace_private(&runs, "0.json", &serde_json::to_vec(&legacy)?)?;
        previous.push((0, runs.join("0.json")));
    }
    previous.sort_unstable_by(|a, b| b.cmp(a));
    let number = previous
        .first()
        .map(|(id, _)| *id)
        .unwrap_or_default()
        .checked_add(1)
        .ok_or("follower run IDs exhausted")?;
    let id = format!("{prefix}{number}");
    let started = json!({"run_id":id,"state":state,"at_ms":crate::shell::now_ms(),"decisions":[]});
    local::replace_private(&runs, &format!("{id}.json"), &serde_json::to_vec(&started)?)?;
    for (_, path) in previous.into_iter().skip(RETAINED_RUNS - 1) {
        #[derive(serde::Deserialize)]
        struct Outcome {
            state: String,
        }
        let outcome: Outcome =
            serde_json::from_reader(std::io::BufReader::new(local::private_file(&path, false)?))?;
        if outcome.state != "failed" {
            std::fs::remove_file(path)?;
        }
    }
    Ok(id)
}

pub(super) struct Journal<'a> {
    dir: &'a Path,
    run_id: String,
    deadline_ms: u64,
    decisions: Vec<Value>,
}

impl<'a> Journal<'a> {
    pub(super) fn new(dir: &'a Path) -> Result<Self, crate::Error> {
        Ok(Self {
            dir,
            run_id: start_run(dir, false)?,
            deadline_ms: crate::shell::now_ms().saturating_add(LIMIT.as_millis() as u64),
            decisions: Vec::new(),
        })
    }

    pub(super) fn record(
        &mut self,
        state: &str,
        reason: &str,
        promotion: Option<&Promotion>,
        wait: Option<Duration>,
        next: &str,
    ) -> Result<(), crate::Error> {
        let now = crate::shell::now_ms();
        let next_check = wait.map(|d| {
            now.saturating_add(d.as_millis() as u64)
                .min(self.deadline_ms)
        });
        let expired = state == "deadline";
        let previous_hold = self
            .decisions
            .last()
            .and_then(|d| d.get("admission"))
            .is_some_and(|a| a == "held");
        let held = state == "holding"
            || (expired && previous_hold)
            || promotion.is_some_and(|p| {
                p.admission_hold.is_some()
                    || matches!(
                        p.result,
                        Promoted::ChecksFailed { .. } | Promoted::RepairPending { .. }
                    )
            });
        let state = if expired { "failed" } else { state };
        let admission = if held {
            "held"
        } else if state == "failed" {
            "unknown"
        } else {
            "open"
        };
        let decision = json!({"state":state,"at_ms":now,"reason":reason,"delivery":promotion.map_or("unknown", |p| p.delivery),
            "admission":admission,"candidate":promotion.map(|p| &p.head),"evidence":promotion.map_or(&[][..],|p| &p.evidence),
            "deadline_ms":self.deadline_ms,"next_check_at_ms":next_check,"next":next,"recovery_owner":"repository owner"});
        self.decisions.push(decision.clone());
        #[derive(serde::Serialize)]
        struct Record<'a> {
            run_id: &'a str,
            #[serde(flatten)]
            current: &'a Value,
            decisions: &'a [Value],
        }
        let record = Record {
            run_id: &self.run_id,
            current: &decision,
            decisions: &self.decisions,
        };
        let bytes = serde_json::to_vec(&record)?;
        local::replace_private(
            &self.dir.join("runs"),
            &format!("{}.json", self.run_id),
            &bytes,
        )?;
        local::replace_private(self.dir, "state.json", &bytes)?;
        if state == "holding" {
            local::replace_private(self.dir, "last-hold", &serde_json::to_vec(&decision)?)?;
        } else if self.dir.join("last-hold").exists() {
            std::fs::remove_file(self.dir.join("last-hold"))?;
        }
        Ok(())
    }
}
