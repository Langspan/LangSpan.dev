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
        let state: serde_json::Map<String, Value> = serde_json::from_reader(
            std::io::BufReader::new(local::private_file(&latest, false)?),
        )?;
        if !state.contains_key("run_id") && !state.contains_key("recovery") {
            return Err(from_before_0_52(&latest));
        }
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
    pub(super) checkpoint: Option<recovery::Checkpoint<'a>>,
    dir: &'a Path,
    pub(super) run_id: String,
    deadline_ms: u64,
    hold: Option<HoldBudget>,
    decisions: Vec<Value>,
}

#[derive(serde::Deserialize)]
struct HoldBudget {
    deadline_ms: u64,
    hold_attempts: usize,
    reason: String,
    terminal: bool,
}

fn from_before_0_52(path: &Path) -> crate::Error {
    format!(
        "follower state from LangSpan < 0.52.0; move {} aside",
        path.display()
    )
    .into()
}

fn previous_hold(dir: &Path) -> Result<Option<HoldBudget>, crate::Error> {
    let latest = dir.join("state.json");
    if !latest.try_exists()? {
        return Ok(None);
    }
    let state: Value = serde_json::from_reader(std::io::BufReader::new(local::private_file(
        &latest, false,
    )?))?;
    let phase = state.get("state").and_then(Value::as_str);
    let count = state.get("hold_attempts").and_then(Value::as_u64);
    if phase == Some("holding")
        || (matches!(phase, Some("failed" | "reconciling")) && count.unwrap_or(0) > 0)
    {
        if count.is_none() || !state.get("terminal").is_some_and(Value::is_boolean) {
            return Err(from_before_0_52(&latest));
        }
        Ok(Some(serde_json::from_value(state)?))
    } else {
        Ok(None)
    }
}

impl HoldBudget {
    fn interrupted(&self) -> bool {
        !self.terminal && (self.deadline_ms <= crate::shell::now_ms() || self.hold_attempts >= RUNS)
    }
}

pub(super) fn unfinished_bounds(state: &serde_json::Map<String, Value>) -> Option<(u64, usize)> {
    if !recovery::unfinished(state) {
        return None;
    }
    let decisions = state
        .get("decisions")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let holds = state
        .get("hold_attempts")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    Some((
        state.get("deadline_ms")?.as_u64()?,
        decisions.max(usize::try_from(holds).unwrap_or(RUNS)),
    ))
}

pub(super) fn expire_orphan(dir: &Path) -> Result<(), crate::Error> {
    local::check_private_directory(dir)?;
    if !previous_hold(dir)?.is_some_and(|h| h.interrupted()) {
        return Ok(());
    }
    let startup = local::private_file(&dir.join("startup.lock"), true)?;
    startup.lock()?;
    let lock = local::private_file(&dir.join("lock"), true)?;
    match lock.try_lock() {
        Err(std::fs::TryLockError::WouldBlock) => return Ok(()),
        result => result?,
    }
    if previous_hold(dir)?.is_some_and(|h| h.interrupted()) {
        let mut journal = Journal::new(dir)?;
        if let Some(error) = journal.interrupted_deadline()? {
            crate::text::log_line::log_json(
                &serde_json::json!({"level":"error","event":"promotion_deadline_reached","path":dir.display().to_string(),"detail":error.to_string()}),
            );
        }
    }
    Ok(())
}

impl<'a> Journal<'a> {
    pub(super) fn recheck_delay(&self) -> Duration {
        let attempts = self.hold.as_ref().map_or(0, |hold| hold.hold_attempts);
        (FIRST_RECHECK * (1 << attempts.min(4))).min(poll())
    }

    pub(super) fn awaiting_recheck(&self) -> bool {
        self.hold.as_ref().is_some_and(|hold| !hold.terminal)
    }

    pub(super) fn new(dir: &'a Path) -> Result<Self, crate::Error> {
        let hold = previous_hold(dir)?;
        Ok(Self {
            checkpoint: None,
            dir,
            run_id: start_run(dir, false)?,
            deadline_ms: crate::shell::now_ms().saturating_add(LIMIT.as_millis() as u64),
            hold,
            decisions: Vec::new(),
        })
    }

    pub(super) fn resume(
        &mut self,
        checkout: Option<(&Path, bool)>,
        mark: &Path,
    ) -> Result<Option<crate::Error>, crate::Error> {
        self.checkpoint = checkout
            .map(|(root, supervisor)| {
                recovery::Checkpoint::open(self.dir, root, supervisor, &self.run_id)
            })
            .transpose()?;
        if self.checkpoint.is_some() && self.hold.as_ref().is_some_and(|hold| hold.terminal) {
            self.hold = None;
        }
        if let Some((root, true)) = checkout
            && !root.try_exists()?
        {
            let reason = format!(
                "the repository owner must restore the missing promotion checkout {}",
                root.display()
            );
            self.record("failed", &reason, None, None, RESTART)?;
            if mark.try_exists()? {
                std::fs::remove_file(mark)?;
            }
            return Ok(Some(reason.into()));
        }
        if mark.try_exists()? && !recovery::unfinished(&recovery::latest(self.dir)?) {
            self.record(
                "submitted",
                "a landing requested another promotion",
                None,
                None,
                "reconcile promotion evidence",
            )?;
            std::fs::remove_file(mark)?;
        }
        self.interrupted_deadline()
    }

    pub(super) fn interrupted_deadline(&mut self) -> Result<Option<crate::Error>, crate::Error> {
        let Some(hold) = &self.hold else {
            return Ok(None);
        };
        if !hold.interrupted() {
            return Ok(None);
        }
        let reason = format!(
            "repository owner must recover promotion; deadline reached during interruption: {}",
            hold.reason
        );
        self.record("deadline", &reason, None, None, RESTART)?;
        Ok(Some(reason.into()))
    }

    pub(super) fn observe(&mut self, state: &str) -> (usize, Duration) {
        if state == "holding" {
            let budget = self.hold.get_or_insert(HoldBudget {
                deadline_ms: self.deadline_ms,
                hold_attempts: 0,
                reason: String::new(),
                terminal: false,
            });
            budget.hold_attempts = budget.hold_attempts.saturating_add(1);
        } else if state != "failed" {
            self.hold = None;
        }
        let (attempts, deadline) = self
            .hold
            .as_ref()
            .map_or((0, self.deadline_ms), |h| (h.hold_attempts, h.deadline_ms));
        (
            attempts,
            Duration::from_millis(deadline.saturating_sub(crate::shell::now_ms())),
        )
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
        let deadline = self
            .hold
            .as_ref()
            .map_or(self.deadline_ms, |h| h.deadline_ms);
        let next_check = wait.map(|d| now.saturating_add(d.as_millis() as u64).min(deadline));
        let expired = state == "deadline";
        let terminal = expired
            || state == "synchronised"
            || (state == "failed"
                && (self.checkpoint.is_some() || self.hold.as_ref().is_some_and(|h| h.terminal)));
        let held = state == "holding"
            || (expired && self.hold.is_some())
            || promotion.is_some_and(|p| {
                p.admission_hold.is_some()
                    || matches!(
                        p.result,
                        Promoted::ChecksFailed { .. } | Promoted::RepairPending { .. }
                    )
            });
        let state = if expired { "failed" } else { state };
        let admission = if held {
            "stopping"
        } else if state == "failed" {
            "unknown"
        } else {
            "open"
        };
        let mut decision = json!({"state":state,"at_ms":now,"reason":reason,"delivery":promotion.map_or("unknown", |p| p.delivery),
            "admission":admission,"candidate":promotion.map(|p| &p.head),"evidence":promotion.map_or(&[][..],|p| &p.evidence),
            "deadline_ms":deadline,"hold_attempts":self.hold.as_ref().map(|h| h.hold_attempts),"terminal":terminal,
            "next_check_at_ms":next_check,"next":next,"recovery_owner":"repository owner"});
        if let Some(checkpoint) = &self.checkpoint {
            if matches!(state, "holding" | "failed") {
                checkpoint.failure(reason);
            }
            checkpoint.annotate(
                decision
                    .as_object_mut()
                    .ok_or("expected a journal decision")?,
            );
        }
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
        local::replace_private(self.dir, "state.json", &bytes)?;
        local::replace_private(
            &self.dir.join("runs"),
            &format!("{}.json", self.run_id),
            &bytes,
        )?;
        if self.hold.is_some() {
            local::replace_private(self.dir, "last-hold", &serde_json::to_vec(&decision)?)?;
        } else if self.dir.join("last-hold").exists() {
            std::fs::remove_file(self.dir.join("last-hold"))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_checkpoint_from_a_newer_build_is_read_without_its_new_field() {
        let dir = super::super::tests::dir("newer-checkpoint");
        local::private_directory(&dir).unwrap();
        let recovery = json!({"root":dir.canonicalize().unwrap(),"destination":null,
            "deadline_ms":crate::shell::now_ms()+60_000,"attempts":0,"candidate":null,"tree":null,
            "pr":null,"workflow_attempts":[],"from_the_future":1});
        let state = json!({"run_id":"1","state":"running","decisions":[],"recovery":recovery});
        local::replace_private(&dir, "state.json", &serde_json::to_vec(&state).unwrap()).unwrap();
        let mut journal = Journal::new(&dir).unwrap();
        assert!(
            journal
                .resume(Some((&dir, false)), &dir.join("again"))
                .unwrap()
                .is_none()
        );
        assert!(journal.checkpoint.is_some());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
