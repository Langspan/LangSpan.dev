use super::*;
use serde_json::{Value, json};

pub(super) struct Journal<'a> {
    dir: &'a Path,
    deadline_ms: u64,
    decisions: Vec<Value>,
}

impl<'a> Journal<'a> {
    pub(super) fn new(dir: &'a Path) -> Self {
        Self {
            dir,
            deadline_ms: crate::shell::now_ms().saturating_add(LIMIT.as_millis() as u64),
            decisions: Vec::new(),
        }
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
            #[serde(flatten)]
            current: &'a Value,
            decisions: &'a [Value],
        }
        let record = Record {
            current: &decision,
            decisions: &self.decisions,
        };
        local::replace_private(self.dir, "state.json", &serde_json::to_vec(&record)?)?;
        if state == "holding" {
            local::replace_private(self.dir, "last-hold", &serde_json::to_vec(&decision)?)?;
        } else if self.dir.join("last-hold").exists() {
            std::fs::remove_file(self.dir.join("last-hold"))?;
        }
        Ok(())
    }
}
