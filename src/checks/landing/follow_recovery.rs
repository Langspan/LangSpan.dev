use super::{LIMIT, RUNS, local};
use crate::Error;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Allowance {
    remaining_hosted_runs: Option<u64>,
    #[serde(default)]
    costs: BTreeMap<String, u64>,
}

impl Allowance {
    fn configured() -> Result<Self, Error> {
        let Some(raw) = std::env::var_os("LANGSPAN_PROMOTION_BUDGET") else {
            return Ok(Self::default());
        };
        let plan: Self =
            serde_json::from_str(raw.to_str().ok_or("invalid UTF-8 in promotion budget")?)?;
        plan.remaining_hosted_runs
            .ok_or("promotion budget needs remaining_hosted_runs")?;
        Ok(plan)
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(in crate::checks::landing) struct Recovery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) push_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pushed_oid: Option<String>,
    pub(super) root: PathBuf,
    destination: Option<[String; 3]>,
    pub(super) deadline_ms: u64,
    attempts: usize,
    candidate: Option<String>,
    tree: Option<String>,
    pr: Option<String>,
    #[serde(default)]
    enqueue_intent: Option<String>,
    #[serde(default)]
    queue_entry_id: Option<String>,
    #[serde(default)]
    failure_reason: Option<String>,
    #[serde(default)]
    inventory_error: Option<String>,
    workflow_attempts: BTreeSet<(u64, u64)>,
    #[serde(default)]
    initial_hosted_runs: Option<u64>,
    #[serde(flatten)]
    allowance: Allowance,
}

pub(in crate::checks::landing) struct Checkpoint<'a> {
    dir: &'a Path,
    data: RefCell<Recovery>,
    actor: &'static str,
    run_id: String,
    replay: Cell<bool>,
    open: RefCell<Option<(u64, String)>>,
}

pub(super) fn latest(dir: &Path) -> Result<Map<String, Value>, Error> {
    let path = dir.join("state.json");
    if !path.try_exists()? {
        return Ok(Map::new());
    }
    let state: Map<String, Value> = serde_json::from_reader(local::private_file(&path, false)?)?;
    if state.contains_key("recovery") || !unfinished(&state) {
        return Ok(state);
    }
    let Some(id) = state
        .get("run_id")
        .and_then(Value::as_str)
        .and_then(|id| id.parse::<u64>().ok())
    else {
        return Ok(state);
    };
    let archived = dir.join("runs").join(format!("{id}.json"));
    if archived.try_exists()? {
        let record: Map<String, Value> =
            serde_json::from_reader(local::private_file(&archived, false)?)?;
        let count = |row: &Map<String, Value>| {
            row.get("decisions")
                .and_then(Value::as_array)
                .map_or(0, Vec::len)
        };
        if record.get("run_id") == state.get("run_id") && count(&record) > count(&state) {
            local::replace_private(dir, "state.json", &serde_json::to_vec(&record)?)?;
            return Ok(record);
        }
    }
    Ok(state)
}

pub(super) fn unfinished(state: &Map<String, Value>) -> bool {
    state.get("terminal").and_then(Value::as_bool) != Some(true)
        && matches!(
            state.get("state").and_then(Value::as_str),
            Some("submitted" | "reconciling" | "holding" | "waiting" | "running")
        )
}

pub(super) fn pending(dir: &Path) -> Result<Option<PathBuf>, Error> {
    let state = latest(dir)?;
    if (!unfinished(&state) || state.get("recovery").is_none_or(Value::is_null))
        && let Some(push) = super::push::next(dir)?
    {
        return Ok(Some(push.root));
    }
    let due = state
        .get("next_check_at_ms")
        .and_then(Value::as_u64)
        .unwrap_or(0)
        .min(
            state
                .get("deadline_ms")
                .and_then(Value::as_u64)
                .unwrap_or(u64::MAX),
        );
    Ok(((unfinished(&state) && due <= crate::shell::now_ms())
        || (!unfinished(&state) && dir.join("again").try_exists()?))
    .then(|| {
        state
            .get("recovery")?
            .get("root")?
            .as_str()
            .map(PathBuf::from)
    })
    .flatten())
}

impl<'a> Checkpoint<'a> {
    pub(super) fn open(
        dir: &'a Path,
        root: &Path,
        supervisor: bool,
        run_id: &str,
    ) -> Result<Self, Error> {
        let state = latest(dir)?;
        let prior = state
            .get("recovery")
            .filter(|r| !r.is_null() && unfinished(&state));
        let root = match root.canonicalize() {
            Err(e)
                if supervisor && e.kind() == std::io::ErrorKind::NotFound && root.is_absolute() =>
            {
                root.to_path_buf()
            }
            result => result?,
        };
        let data: Recovery = if let Some(prior) = prior {
            serde_json::from_value(prior.clone())?
        } else {
            let allowance = if supervisor
                && let Some(previous) = state.get("recovery").filter(|r| !r.is_null())
            {
                serde_json::from_value::<Recovery>(previous.clone())?.allowance
            } else {
                Allowance::configured()?
            };
            let (deadline_ms, attempts) =
                super::journal::unfinished_bounds(&state).unwrap_or_else(|| {
                    (
                        crate::shell::now_ms().saturating_add(LIMIT.as_millis() as u64),
                        0,
                    )
                });
            Recovery::new(root.clone(), deadline_ms, attempts, allowance)
        };
        if data.root != root {
            return Err("promotion journal belongs to another checkout".into());
        }
        let replay = prior.is_some() && (data.push_key.is_none() || data.attempts > 0);
        Ok(Self {
            dir,
            run_id: run_id.to_owned(),
            data: RefCell::new(data),
            replay: Cell::new(replay),
            open: RefCell::default(),
            actor: if supervisor { "supervisor" } else { "follower" },
        })
    }

    pub(super) fn remaining(&self) -> (usize, Duration) {
        let data = self.data.borrow();
        (
            RUNS.saturating_sub(data.attempts),
            Duration::from_millis(data.deadline_ms.saturating_sub(crate::shell::now_ms())),
        )
    }

    pub(in crate::checks::landing) fn watch_since(&self) -> String {
        let data = self.data.borrow();
        crate::time::clock::utc(data.deadline_ms.saturating_sub(LIMIT.as_millis() as u64))
    }

    pub(in crate::checks::landing) fn inventory_unavailable(
        &self,
        error: Error,
    ) -> Result<(), Error> {
        let mut data = self.data.borrow_mut();
        data.inventory_error = Some(error.to_string());
        let bounded = data.allowance.remaining_hosted_runs.is_some();
        drop(data);
        self.save("read hosted workflow inventory")?;
        if bounded { Err(error) } else { Ok(()) }
    }

    pub(in crate::checks::landing) fn replay(&self) -> Option<Option<(String, String)>> {
        let data = self.data.borrow();
        self.replay
            .get()
            .then(|| data.pr.clone().zip(data.candidate.clone()))
    }

    pub(in crate::checks::landing) fn expect_open(&self, number: u64, branch: String) {
        self.open.replace(Some((number, branch)));
    }

    pub(in crate::checks::landing) fn take_open(&self) -> Option<(u64, String)> {
        self.open.take()
    }

    pub(in crate::checks::landing) fn reconciled(&self) {
        self.replay.set(false);
    }

    pub(super) fn annotate(&self, state: &mut Map<String, Value>) {
        let data = self.data.borrow();
        state.insert("actor".into(), json!(self.actor));
        state.insert("deadline_ms".into(), json!(data.deadline_ms));
        state.insert(
            "remaining_retries".into(),
            json!(RUNS.saturating_sub(data.attempts)),
        );
        state.insert("recovery".into(), json!(*data));
        state.insert("candidate".into(), json!(data.candidate));
    }

    pub(super) fn failure(&self, reason: &str) {
        self.data.borrow_mut().failure_reason = Some(reason.to_owned());
    }

    fn save(&self, next: &str) -> Result<(), Error> {
        let mut state = latest(self.dir)?;
        if state.get("run_id").and_then(Value::as_str) != Some(self.run_id.as_str()) {
            state.insert("decisions".into(), json!([]));
        }
        state.insert("run_id".into(), json!(self.run_id));
        state.insert("at_ms".into(), json!(crate::shell::now_ms()));
        state.insert(
            "reason".into(),
            json!(self.data.borrow().failure_reason.as_deref().unwrap_or(next)),
        );
        state.insert("state".into(), json!("reconciling"));
        state.insert("terminal".into(), json!(false));
        state.insert("next".into(), json!(next));
        state.insert("next_check_at_ms".into(), Value::Null);
        self.annotate(&mut state);
        let bytes = serde_json::to_vec(&state)?;
        local::replace_private(self.dir, "state.json", &bytes)?;
        local::replace_private(
            &self.dir.join("runs"),
            &format!("{}.json", self.run_id),
            &bytes,
        )?;
        Ok(())
    }

    pub(super) fn begin(&self) -> Result<(), Error> {
        let fresh = self.data.borrow().attempts == 0 && !self.replay.get();
        self.data.borrow_mut().attempts += 1;
        if fresh && self.data.borrow().push_key.is_none() {
            return Ok(());
        }
        self.start_probe()
    }

    pub(in crate::checks::landing) fn start_probe(&self) -> Result<(), Error> {
        self.save("reconcile promotion with the remote and coordinator")
    }

    pub(in crate::checks::landing) fn bind(
        &self,
        repo: &str,
        onto: &str,
        into: &str,
    ) -> Result<(), Error> {
        let target = [repo.to_owned(), onto.to_owned(), into.to_owned()];
        let mut data = self.data.borrow_mut();
        if let Some(bound) = &data.destination {
            return if bound == &target {
                Ok(())
            } else {
                Err("promotion destination changed during recovery".into())
            };
        }
        data.destination = Some(target);
        drop(data);
        self.save("read current promotion evidence")
    }

    pub(in crate::checks::landing) fn candidate(
        &self,
        root: &Path,
        head: &str,
        pr: Option<&str>,
    ) -> Result<(), Error> {
        let mut data = self.data.borrow_mut();
        if data.candidate.as_deref() == Some(head) && (pr.is_none() || data.pr.as_deref() == pr) {
            return Ok(());
        }
        if data.candidate.as_deref() != Some(head) {
            data.tree = Some(crate::checks::landing::checkout::policy_tree(root, head)?);
            data.candidate = Some(head.to_owned());
            data.pr = None;
        }
        data.enqueue_intent = None;
        data.queue_entry_id = None;
        if let Some(url) = pr {
            data.pr = Some(url.to_owned());
        }
        drop(data);
        self.save("reconcile the candidate and its pull request")
    }

    pub(in crate::checks::landing) fn needs_candidate(&self) -> bool {
        self.data.borrow().candidate.is_none()
    }

    pub(in crate::checks::landing) fn pushed_oid(&self) -> Option<String> {
        self.data.borrow().pushed_oid.clone()
    }

    pub(in crate::checks::landing) fn unconfirmed_pr_head(&self) -> Option<String> {
        let data = self.data.borrow();
        (self.replay.get() && data.pr.is_none())
            .then(|| data.candidate.clone())
            .flatten()
    }

    pub(in crate::checks::landing) fn observed(&self, id: u64, attempt: u64) -> Result<(), Error> {
        if self
            .data
            .borrow_mut()
            .workflow_attempts
            .insert((id, attempt))
        {
            self.save("verify the observed workflow attempt")?;
        }
        Ok(())
    }

    pub(in crate::checks::landing) fn reconcile_inventory(
        &self,
        runs: BTreeSet<(u64, u64)>,
    ) -> Result<(), Error> {
        let mut data = self.data.borrow_mut();
        if let (Some(initial), Some(remaining)) = (
            data.initial_hosted_runs,
            data.allowance.remaining_hosted_runs,
        ) {
            data.allowance.remaining_hosted_runs =
                Some(remaining.min(initial.saturating_sub(runs.len() as u64)));
        }
        data.workflow_attempts.extend(runs);
        data.inventory_error = None;
        drop(data);
        self.save("reconcile hosted workflow attempts")
    }

    pub(in crate::checks::landing) fn reserve(&self, action: &str) -> Result<(), Error> {
        self.reserve_action(action, None)
    }

    pub(in crate::checks::landing) fn reserve_enqueue(&self, intent: &str) -> Result<(), Error> {
        self.reserve_action("enqueue", Some(intent))
    }

    pub(in crate::checks::landing) fn enqueue_receipt(&self) -> (Option<String>, Option<String>) {
        let data = self.data.borrow();
        (data.enqueue_intent.clone(), data.queue_entry_id.clone())
    }

    pub(in crate::checks::landing) fn confirm_entry(&self, entry: &str) -> Result<(), Error> {
        self.data.borrow_mut().queue_entry_id = Some(entry.to_owned());
        self.save("observe the confirmed queue entry")
    }

    fn reserve_action(&self, action: &str, intent: Option<&str>) -> Result<(), Error> {
        if self.remaining().1.is_zero() {
            return Err(format!("original promotion deadline reached before {action}").into());
        }
        let mut data = self.data.borrow_mut();
        if let Some(available) = data.allowance.remaining_hosted_runs {
            let cost = data
                .allowance
                .costs
                .get(action)
                .ok_or_else(|| format!("no hosted-run allowance for {action}"))?;
            data.allowance.remaining_hosted_runs =
                Some(available.checked_sub(*cost).ok_or_else(|| {
                    format!("{action} needs {cost} hosted attempts, {available} remain")
                })?);
        }
        if let Some(intent) = intent {
            data.enqueue_intent = Some(intent.to_owned());
        }
        drop(data);
        self.save(action)
    }
}

impl Recovery {
    fn new(root: PathBuf, deadline_ms: u64, attempts: usize, allowance: Allowance) -> Self {
        Self {
            root,
            deadline_ms,
            attempts,
            initial_hosted_runs: allowance.remaining_hosted_runs,
            allowance,
            push_key: None,
            pushed_oid: None,
            destination: None,
            candidate: None,
            tree: None,
            pr: None,
            enqueue_intent: None,
            queue_entry_id: None,
            failure_reason: None,
            inventory_error: None,
            workflow_attempts: BTreeSet::new(),
        }
    }

    pub(in crate::checks::landing) fn for_push(
        root: &Path,
        key: String,
        candidate: &str,
        tree: &str,
        at: u64,
    ) -> Result<Self, Error> {
        let mut data = Self::new(
            root.canonicalize()?,
            at.saturating_add(LIMIT.as_millis() as u64),
            0,
            Allowance::configured()?,
        );
        data.push_key = Some(key);
        data.pushed_oid = Some(candidate.to_owned());
        data.candidate = Some(candidate.to_owned());
        data.tree = Some(tree.to_owned());
        Ok(data)
    }
}
