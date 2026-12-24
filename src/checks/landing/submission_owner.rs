use super::{
    Error, Landed, child, directory, gate, local, lock, read, recover_push, settled, update,
};
use std::{fmt, io::Write, path::Path, time::Instant};

const ATTEMPTS: usize = 3;

#[derive(Debug)]
pub(in crate::checks::landing) struct Transient(pub(in crate::checks::landing) String);

impl fmt::Display for Transient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Transient {}

pub(super) fn log(dir: &Path, cause: &str) -> Result<(), Error> {
    writeln!(local::open_to_append(&dir.join("owner.log"))?, "{cause}")?;
    Ok(())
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
    for attempt in 1..=ATTEMPTS {
        let receipt = read(&dir)?;
        if receipt.result.is_some() && !receipt.needs_confirmation() {
            break;
        }
        let status = child(state, "land-resume", workspace, key)
            .and_then(|mut cmd| Ok(crate::process::group::spawn_detached(&mut cmd)?.wait()?));
        let cause = match status {
            Ok(status) if status.success() => break,
            Ok(status) => format!("landing owner stopped ({status})"),
            Err(e) => format!("cannot run the landing owner: {e}"),
        };
        log(&dir, &format!("Attempt {attempt} of {ATTEMPTS}: {cause}"))?;
        if attempt == ATTEMPTS {
            let r = read(&dir)?;
            let last = r.detail.as_ref().and_then(|v| v.as_str()).unwrap_or(&cause);
            fail(
                state,
                &dir,
                &format!("{last} ({attempt} attempts, {cause})"),
            )?;
        }
    }
    Ok(())
}

fn fail(state: &Path, dir: &Path, cause: &str) -> Result<(), Error> {
    let receipt = read(dir)?;
    if receipt.result.is_some() {
        return Ok(());
    }
    let unresolved = if receipt.push.is_some() {
        match recover_push(state, dir, &receipt) {
            Ok(true) => {
                log(dir, cause)?;
                return Ok(());
            }
            Ok(false) => {
                match crate::checks::landing::queue(state, &receipt.workspace, &receipt.onto) {
                    Ok(queue) => queue.holder.is_some(),
                    Err(e) => {
                        log(dir, &format!("Cannot verify the push turn: {e}"))?;
                        true
                    }
                }
            }
            Err(e) => {
                log(dir, &format!("Cannot confirm the remote push: {e}"))?;
                true
            }
        }
    } else {
        false
    };
    let (tag, action) = if unresolved {
        (
            "push_unknown",
            "Verify the remote branch against the saved candidate before resubmitting.",
        )
    } else {
        (
            "failed",
            "Inspect owner.log, resolve the cause and submit the same reviewed IDs.",
        )
    };
    let detail = format!("{cause}. {action}");
    log(dir, &detail)?;
    update(dir, |r| {
        if r.result.is_none() {
            r.result = Some(tag.into());
            r.detail = Some(detail.into());
        }
    })
}

fn own(state: &Path, dir: &Path) -> Result<(), Error> {
    let _owner = lock(dir, "owner.lock")?;
    let receipt = read(dir)?;
    if receipt.needs_confirmation() {
        recover_push(state, dir, &receipt)?;
        return Ok(());
    }
    if receipt.result.is_some() {
        return Ok(());
    }
    let result = run(state, dir, &receipt);
    let Err(error) = result else { return Ok(()) };
    if read(dir)?.result.is_some() {
        log(dir, &error.to_string())?;
        return Ok(());
    }
    if error.is::<crate::checks::integrate::FetchError>()
        || error.is::<Transient>()
        || matches!(
            error.downcast_ref::<crate::ipc::client::ClientError>(),
            Some(
                crate::ipc::client::ClientError::Unavailable(_)
                    | crate::ipc::client::ClientError::TimedOut(_)
            )
        )
    {
        let cause = error.to_string();
        log(dir, &cause)?;
        update(dir, |r| r.detail = Some(cause.into()))?;
        return Err(error);
    }
    fail(state, dir, &error.to_string())
}

fn run(state: &Path, dir: &Path, receipt: &super::Receipt) -> Result<(), Error> {
    if recover_push(state, dir, receipt)? {
        return Ok(());
    }
    let config = gate::read(
        &receipt.root,
        "HEAD",
        Instant::now() + crate::checks::landing::GIT_BUDGET,
    )?;
    if config.onto != receipt.onto || config.remote != receipt.remote {
        return Err("landing destination changed after review; inspect the receipt".into());
    }
    let id = crate::checks::landing::fresh_id(&receipt.ticket, "submission", &[]);
    update(dir, |r| {
        r.owner_pid = Some(std::process::id());
        r.ticket.clone_from(&id);
    })?;
    let out = gate::land_commits(
        state,
        &receipt.root,
        &id,
        &receipt.commits,
        &crate::shell::sender::Sender::recorded(Some(receipt.session.clone()), "given"),
        3600,
    )?;
    match &out.landing {
        Landed::Busy { reason, .. }
            if *reason != crate::checks::landing::Unavailable::Cancelled =>
        {
            Err(Transient(format!("could not take the push turn: {reason:?}")).into())
        }
        Landed::NotPushed { error, .. } => Err(Transient(error.clone()).into()),
        landed => settled(dir, landed, &out.log),
    }
}
