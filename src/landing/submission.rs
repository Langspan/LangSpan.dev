use super::{Landed, gate};
use crate::{Error, fs::local, integrate, store::wall_now_ms as now_ms};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Instant,
};

mod batch_run;
mod reviewed;
pub(super) use batch_run::BatchRun;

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

#[derive(Serialize, Deserialize)]
struct GateRun {
    check_id: String,
    start_ms: u64,
    end_ms: Option<u64>,
}

#[derive(Serialize, Deserialize)]
struct PendingPush {
    id: String,
    record: langspan_core::Command,
    picked: Vec<String>,
}

pub(super) fn directory(state: &Path, workspace: &str, key: &str) -> PathBuf {
    state.join("land-submissions").join(workspace).join(key)
}

fn lock(dir: &Path, name: &str) -> Result<File, Error> {
    let file = local::private_file(&dir.join(name), true)?;
    file.lock()?;
    Ok(file)
}

fn read(dir: &Path) -> Result<Receipt, Error> {
    let bytes = local::read_private(&dir.join("receipt.json"), 4 * 1024 * 1024)?
        .ok_or("landing submission has no receipt")?;
    Ok(serde_json::from_slice(&bytes)?)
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
    let (snapshot, _) = crate::client::status_from(state, &["workspaces"])?;
    let (root, workspace) = gate::registered(&snapshot, root, deadline)?;
    let config = gate::read(&root, "HEAD", deadline)?;
    let commits = select(&root, &config, deadline)?;
    let key = super::batch::key(Some(session), &commits);
    let dir = directory(state, &workspace, &key);
    local::private_directory(&dir)?;
    let guard = lock(&dir, "receipt.lock")?;
    if dir.join("receipt.json").try_exists()? {
        let saved = read(&dir)?;
        if saved.root != root || saved.onto != config.onto || saved.remote != config.remote {
            return Err("the accepted landing destination changed; inspect its receipt".into());
        }
    } else {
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
    let pending = read(&dir)?.result.is_none();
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
    let dir = directory(state, workspace, key);
    if read(&dir)?.root != root.canonicalize()? {
        return Ok(None);
    }
    if !start(state, workspace, key, &dir)?.wait()?.success() {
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
    let mut cmd = child(state, "land-supervise", workspace, key)?;
    let log = local::private_file(&dir.join("owner.log"), true)?;
    cmd.stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log);
    Ok(crate::process::group::spawn_detached(&mut cmd)?)
}

pub fn resume(state: &Path, workspace: &str, key: &str, supervise: bool) -> Result<(), Error> {
    for id in [workspace, key] {
        if Path::new(id).file_name() != Some(std::ffi::OsStr::new(id)) {
            return Err("invalid landing submission identifier".into());
        }
    }
    let dir = directory(state, workspace, key);
    if !supervise {
        return own(state, &dir);
    }
    let _guard = lock(&dir, "supervisor.lock")?;
    for _ in 0..3 {
        if read(&dir)?.result.is_some() {
            return Ok(());
        }
        let mut owner = child(state, "land-resume", workspace, key)?;
        let status = crate::process::group::spawn_detached(&mut owner)?.wait()?;
        if status.success() {
            return Ok(());
        }
    }
    let message = format!(
        "Landing interrupted repeatedly. Inspect {} and submit the same reviewed IDs to resume.",
        dir.join("owner.log").display()
    );
    update(&dir, |r| r.detail = Some(message.clone().into()))?;
    Err(message.into())
}

fn own(state: &Path, dir: &Path) -> Result<(), Error> {
    let _owner = lock(dir, "owner.lock")?;
    let receipt = read(dir)?;
    if receipt.result.is_some() {
        return Ok(());
    }
    let config = gate::read(&receipt.root, "HEAD", Instant::now() + super::GIT_BUDGET)?;
    if config.onto != receipt.onto || config.remote != receipt.remote {
        return Err("landing destination changed after review; inspect the receipt".into());
    }
    if recover_push(state, dir, &receipt)? {
        return Ok(());
    }
    let id = super::fresh_id(&receipt.ticket, "submission", &[]);
    update(dir, |r| {
        r.owner_pid = Some(std::process::id());
        r.ticket.clone_from(&id);
    })?;
    let result = gate::land_commits(
        state,
        &receipt.root,
        &id,
        &receipt.commits,
        Some(&receipt.session),
        3600,
    );
    complete(state, dir, &result)
}

fn recover_push(state: &Path, dir: &Path, receipt: &Receipt) -> Result<bool, Error> {
    let Some(push) = &receipt.push else {
        return Ok(false);
    };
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
        let landing = match super::record_pushed(state, &push.id, push.record.clone()) {
            Ok(landing) => landing,
            Err(error) => {
                update(dir, |r| {
                    r.result = Some("pushed_not_recorded".into());
                    r.confirmed_push_ms.get_or_insert(confirmed);
                    r.detail = Some(error.to_string().into());
                })?;
                return Ok(true);
            }
        };
        let commits = push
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
            r.detail =
                Some(serde_json::json!({"result":"landed", "landing":landing, "reconciled":true}));
        })?;
        return Ok(true);
    }
    if Some(&tip) == receipt.base_oid.as_ref() {
        return Ok(false);
    }
    update(dir, |r| {
        r.result = Some("push_unknown".into());
        r.detail = Some(serde_json::json!({"remote_oid":tip, "candidate":candidate}));
    })?;
    Ok(true)
}

pub(super) fn settled(dir: &Path, landed: &Landed) -> Result<(), Error> {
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

fn complete(
    state: &Path,
    dir: &Path,
    outcome: &Result<gate::GatedLanding, Error>,
) -> Result<(), Error> {
    match outcome {
        Ok(out) => settled(dir, &out.landing),
        Err(e) => {
            let receipt = read(dir)?;
            if receipt.result.is_some() {
                return Ok(());
            }
            if recover_push(state, dir, &receipt)? {
                return Ok(());
            }
            update(dir, |r| {
                r.result = Some("failed".into());
                r.detail = Some(e.to_string().into());
            })
        }
    }
}
