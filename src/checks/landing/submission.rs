use super::follow::recovery::Recovery;
use super::{Landed, gate};
use crate::{Error, checks::integrate, fs::local, store::wall_now_ms as now_ms};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Instant,
};

#[path = "submission_batch_run.rs"]
mod batch_run;
#[path = "submission_direct.rs"]
mod direct;
#[path = "submission_owner.rs"]
mod owner;
#[path = "submission_reviewed.rs"]
mod reviewed;
pub(super) use batch_run::BatchRun;
pub(super) use direct::Direct;
pub(super) use owner::Transient;
pub use owner::resume;

#[derive(Serialize, Deserialize)]
struct Receipt {
    workspace: String,
    root: PathBuf,
    session: String,
    commits: Vec<String>,
    remote: String,
    onto: String,
    ready_ms: u64,
    queued_ms: Option<u64>,
    selected_ms: Option<u64>,
    gates: Vec<GateRun>,
    gate_start_ms: Option<u64>,
    gate_end_ms: Option<u64>,
    confirmed_push_ms: Option<u64>,
    commit_oid: Option<String>,
    base_oid: Option<String>,
    push: Option<PendingPush>,
    owner_pid: Option<u32>,
    ticket: String,
    result: Option<String>,
    detail: Option<serde_json::Value>,
}

impl Receipt {
    fn needs_confirmation(&self) -> bool {
        self.push.is_some()
            && matches!(
                self.result.as_deref(),
                Some("push_unknown" | "pushed_not_recorded")
            )
    }
}

#[derive(Serialize, Deserialize)]
struct GateRun {
    check_id: String,
    start_ms: u64,
    end_ms: Option<u64>,
}

#[derive(Serialize, Deserialize)]
struct PendingPush {
    #[serde(flatten)]
    push: Push,
    picked: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Push {
    id: String,
    record: langspan_core::Command,
    promotion: Option<Recovery>,
}

pub(super) fn directory(state: &Path, workspace: &str, key: &str) -> PathBuf {
    state.join("land-submissions").join(workspace).join(key)
}

fn attempt_key(key: &str, number: u64) -> String {
    if number == 0 {
        key.to_owned()
    } else {
        format!("{key}-{number}")
    }
}

fn current_number(dir: &Path) -> Result<u64, Error> {
    Ok(local::read_private(&dir.join("current"), 32)?
        .map(|bytes| serde_json::from_slice(&bytes))
        .transpose()?
        .unwrap_or(0))
}

pub(super) fn current_key(state: &Path, workspace: &str, key: &str) -> Result<String, Error> {
    Ok(attempt_key(
        key,
        current_number(&directory(state, workspace, key))?,
    ))
}

fn lock(dir: &Path, name: &str) -> Result<File, Error> {
    let file = local::private_file(&dir.join(name), true)?;
    file.lock()?;
    Ok(file)
}

fn read(dir: &Path) -> Result<Receipt, Error> {
    let bytes = local::read_private(&dir.join("receipt.json"), 4 * 1024 * 1024)?
        .ok_or("landing submission has no receipt")?;
    let path = dir.join("receipt.json");
    serde_json::from_slice(&bytes).map_err(|error| {
        crate::text::newer_record(&path, &error).map_or_else(|| Error::from(error), Error::from)
    })
}

fn save(dir: &Path, receipt: &Receipt) -> Result<(), Error> {
    local::replace_private(dir, "receipt.json", &serde_json::to_vec(receipt)?)
}

fn update(dir: &Path, change: impl FnOnce(&mut Receipt)) -> Result<(), Error> {
    let _lock = lock(dir, "receipt.lock")?;
    let mut receipt = read(dir)?;
    change(&mut receipt);
    save(dir, &receipt)
}

pub(super) fn queued(dir: &Path, queued_ms: u64) -> Result<bool, Error> {
    if !dir.join("receipt.json").try_exists()? || read(dir)?.result.is_some() {
        return Ok(false);
    }
    update(dir, |r| {
        r.queued_ms.get_or_insert(queued_ms);
    })?;
    Ok(true)
}

pub(super) fn pending(
    state: &Path,
    root: &Path,
    target: &super::Target,
    key: &str,
) -> Result<bool, Error> {
    let dir = directory(state, &target.workspace_id, key);
    let receipt = read(&dir)?;
    if receipt.root != root || receipt.remote != target.remote || receipt.onto != target.onto {
        return Err("batch destination differs from the reviewed submission".into());
    }
    Ok(receipt.result.is_none() && !recover_push(state, &dir, &receipt)?)
}

pub fn submit(
    state: &Path,
    root: &Path,
    session: &str,
    commits: &[String],
) -> Result<PathBuf, Error> {
    submit_selected(state, root, session, |root, _, deadline| {
        let picks = integrate::pick::picks(root, commits, deadline)?;
        if picks.is_empty() || !picks.iter().map(|pick| &pick.commit).eq(commits) {
            return Err("submit the full commit IDs accepted by review, oldest first".into());
        }
        Ok(commits.to_vec())
    })
}

pub(crate) fn submit_reviewed(
    state: &Path,
    root: &Path,
    session: &str,
    tip: &str,
) -> Result<PathBuf, Error> {
    submit_selected(state, root, session, |root, config, deadline| {
        reviewed::commits(root, config, session, tip, deadline)
    })
}

fn submit_selected(
    state: &Path,
    root: &Path,
    session: &str,
    select: impl FnOnce(&Path, &gate::Config, Instant) -> Result<Vec<String>, Error>,
) -> Result<PathBuf, Error> {
    let ready_ms = now_ms();
    let deadline = Instant::now() + super::GIT_BUDGET;
    let (snapshot, _) = crate::ipc::client::status_from(state, &["workspaces"])?;
    let (root, workspace) = gate::registered(&snapshot, root, deadline)?;
    let config = gate::read(&root, "HEAD", deadline)?;
    let commits = select(&root, &config, deadline)?;
    let first = super::batch::key(Some(session), &commits);
    let series = directory(state, &workspace, &first);
    local::private_directory(&series)?;
    let guard = lock(&series, "submit.lock")?;
    let current = current_number(&series)?;
    let mut number = current;
    let mut key = attempt_key(&first, number);
    let mut dir = directory(state, &workspace, &key);
    if dir.join("receipt.json").try_exists()? {
        let saved = read(&dir)?;
        if saved.root != root || saved.onto != config.onto || saved.remote != config.remote {
            return Err("the accepted landing destination changed; inspect its receipt".into());
        }
        if saved.result.as_deref() == Some("failed") {
            number = number
                .checked_add(1)
                .ok_or("submission attempt count exhausted")?;
            key = attempt_key(&first, number);
            dir = directory(state, &workspace, &key);
        }
    }
    if !dir.join("receipt.json").try_exists()? {
        save(
            &dir,
            &Receipt {
                workspace: workspace.clone(),
                root,
                session: session.into(),
                commits,
                remote: config.remote,
                onto: config.onto,
                ready_ms,
                queued_ms: None,
                selected_ms: None,
                gates: Vec::new(),
                gate_start_ms: None,
                gate_end_ms: None,
                confirmed_push_ms: None,
                commit_oid: None,
                base_oid: None,
                push: None,
                owner_pid: None,
                ticket: key.clone(),
                result: None,
                detail: None,
            },
        )?;
    }
    if number != current {
        local::replace_private(&series, "current", &serde_json::to_vec(&number)?)?;
    }
    let receipt = read(&dir)?;
    let pending = receipt.result.is_none() || receipt.needs_confirmation();
    drop(guard);
    if pending {
        start(state, &workspace, &key, &dir)?;
    }
    Ok(dir.join("receipt.json"))
}

fn child(state: &Path, action: &str, workspace: &str, key: &str) -> Result<Command, Error> {
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.arg("--state-dir")
        .arg(state)
        .args([action, workspace, key]);
    Ok(cmd)
}

pub(super) fn after_green(
    state: &Path,
    root: &Path,
    workspace: &str,
    key: &str,
) -> Result<Option<String>, Error> {
    let key = current_key(state, workspace, key)?;
    let dir = directory(state, workspace, &key);
    if read(&dir)?.root != root.canonicalize()? {
        return Ok(None);
    }
    if !start(state, workspace, &key, &dir)?.wait()?.success() {
        return Err("the landing supervisor stopped; inspect owner.log".into());
    }
    Ok(read(&dir)?.result)
}

fn start(
    state: &Path,
    workspace: &str,
    key: &str,
    dir: &Path,
) -> Result<std::process::Child, Error> {
    let log = local::open_to_append(&dir.join("owner.log"))?;
    child(state, "land-supervise", workspace, key).and_then(|mut cmd| {
        cmd.stdin(Stdio::null()).stdout(log.try_clone()?).stderr(log);
        Ok(crate::process::group::spawn_detached(&mut cmd)?)
    }).or_else(|error| {
        owner::log(dir, &format!("Cannot start the landing supervisor: {error}. Submit the same reviewed IDs to resume."))?;
        Err(error)
    })
}

impl Push {
    fn confirm(
        &self,
        state: &Path,
        root: &Path,
    ) -> Result<(langspan_core::Landing, Option<gate::AfterLand>), Error> {
        let result = super::ask(state, self.id.clone(), self.record.clone())?;
        let langspan_core::Outcome::Landed { landing } = result.outcome else {
            return Err(format!(
                "unexpected reply to recording the landing: {:?}",
                result.outcome
            )
            .into());
        };
        let promotion = self
            .promotion
            .as_ref()
            .map(|push| super::follow::start(state, root, push))
            .transpose()?;
        Ok((landing, promotion))
    }
}

fn recover_push(state: &Path, dir: &Path, receipt: &Receipt) -> Result<bool, Error> {
    let Some(pending) = &receipt.push else {
        return Ok(false);
    };
    let push = &pending.push;
    let langspan_core::Command::RecordLanding {
        workspace_id,
        onto,
        commit_oid: candidate,
        ..
    } = &push.record
    else {
        return Err("invalid submission push record".into());
    };
    if workspace_id != &receipt.workspace
        || onto != &receipt.onto
        || Some(candidate) != receipt.commit_oid.as_ref()
    {
        return Err("push destination differs from the accepted landing".into());
    }
    let deadline = Instant::now() + super::GIT_BUDGET;
    let tip = integrate::remote_tip(&receipt.root, &receipt.remote, &receipt.onto, deadline)?;
    if integrate::is_ancestor(&receipt.root, candidate, &tip, deadline)? {
        let confirmed = now_ms();
        let mut recovered = push.clone();
        if recovered.promotion.is_none()
            && let Some(base) = &receipt.base_oid
        {
            recovered.promotion = batch_run::promotion(
                &receipt.root,
                base,
                &push.id,
                &push.record,
                receipt.gate_end_ms.unwrap_or(receipt.ready_ms),
            )?;
        }
        let (landing, promotion) = match recovered.confirm(state, &receipt.root) {
            Ok(result) => result,
            Err(error) => {
                owner::log(
                    dir,
                    &format!("pushed but could not record the landing: {error}"),
                )?;
                update(dir, |r| {
                    r.result = Some("pushed_not_recorded".into());
                    r.confirmed_push_ms.get_or_insert(confirmed);
                    r.detail = Some(error.to_string().into());
                })?;
                return Ok(true);
            }
        };
        let commits = pending
            .picked
            .iter()
            .map(|picked| {
                landing
                    .rebased
                    .iter()
                    .find(|r| &r.from == picked)
                    .map_or_else(|| picked.clone(), |r| r.to.clone())
            })
            .collect::<Vec<_>>();
        super::promote::repair::record_landed_commits(
            state,
            workspace_id,
            &receipt.session,
            &commits,
        );
        update(dir, |r| {
            r.result = Some("landed".into());
            r.confirmed_push_ms.get_or_insert(confirmed);
            r.detail = Some(
                serde_json::json!({"result":"landed", "landing":landing, "reconciled":true, "promotion":promotion}),
            );
        })?;
        return Ok(true);
    }
    if Some(&tip) == receipt.base_oid.as_ref() {
        return Ok(false);
    }
    owner::log(
        dir,
        &format!("Cannot confirm push of {candidate}. The remote is at {tip}."),
    )?;
    update(dir, |r| {
        r.result = Some("push_unknown".into());
        r.detail = Some(serde_json::json!({"remote_oid":tip, "candidate":candidate}));
    })?;
    Ok(true)
}

pub(super) fn settled(dir: &Path, landed: &Landed, log: &Path) -> Result<(), Error> {
    if read(dir)?.result.is_some() {
        return Ok(());
    }
    if landed.exit_code() != 0 {
        owner::log(dir, &super::batch::failure(landed, log))?;
    } else if let Landed::Landed {
        unfinished_push: Some(error),
        ..
    } = landed
    {
        owner::log(dir, error)?;
    }
    if matches!(landed, Landed::NotPushed { .. }) {
        return update(dir, |r| r.push = None);
    }
    let mut report = serde_json::to_value(landed)?;
    if let Some(fields) = report.as_object_mut() {
        fields.retain(|key, _| {
            matches!(
                key.as_str(),
                "result"
                    | "reason"
                    | "red"
                    | "fix_line"
                    | "queued"
                    | "landing"
                    | "check_id"
                    | "remote_oid"
                    | "target_oid"
                    | "verify"
                    | "error"
            )
        });
    }
    let tag = report
        .get("result")
        .and_then(serde_json::Value::as_str)
        .ok_or("missing landing outcome")?
        .to_owned();
    update(dir, |r| {
        if r.result.is_none() {
            r.detail = Some(report);
            if !matches!(landed, Landed::LineStopped { queued: true, .. }) {
                r.result = Some(tag);
            }
        }
    })
}

#[cfg(test)]
mod newer_tests {
    use super::*;

    #[test]
    fn a_receipt_with_a_command_this_build_lacks_names_the_file() {
        let dir = std::env::temp_dir().join(format!("ls-receipt-newer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        local::replace_private(
            &dir,
            "receipt.json",
            br#"{"push":{"id":"p","record":{"op":"from_the_future"},"promotion":null,"picked":[]}}"#,
        )
        .unwrap();
        let shown = dir.join("receipt.json").display().to_string();
        assert_eq!(
            read(&dir).err().unwrap().to_string(),
            format!(
                "{shown} was written by a newer LangSpan (`from_the_future` is unknown to this build); upgrade, or move {shown} aside"
            )
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
#[path = "../../../tests/properties/landing_submission.rs"]
mod landing_properties;
