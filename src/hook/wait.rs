//! A tool call admitted after a wait for a current holder (roadmap B28,
//! [ADR 0036](../../docs/adr/0036-coordination-policies.md)) holds its
//! admission under a second request ID: the first one's receipt is the
//! conflict that started the wait. Its pre-tool hook run leaves a mark for
//! the post-tool run, which then observes and completes that admission.
//!
//! One owner-only file per tool call under `STATE/waited/`, named by a
//! digest of the operation ID. It is read, not removed, so a post-tool event
//! the host delivers twice finds the same admission; marks a day old are
//! removed at a later mark.

use crate::ids::admission_id;
use std::path::{Path, PathBuf};

const DIR: &str = "waited";
const MAX_AGE: std::time::Duration = std::time::Duration::from_secs(24 * 3600);

fn path(state_dir: &Path, operation_id: &str) -> PathBuf {
    let name = crate::ids::sha256::hex(&crate::ids::sha256::digest(operation_id.as_bytes()));
    state_dir.join(DIR).join(&name[..32])
}

/// The admission the post-tool run of `operation_id` observes: the one
/// asked for after a wait when the pre-tool run left a mark, else `first`.
pub(crate) fn admission_of(state_dir: &Path, operation_id: &str, first: &str) -> String {
    prior(state_dir, operation_id, first).0
}

pub(crate) fn prior(
    state_dir: &Path,
    operation_id: &str,
    first: &str,
) -> (String, Vec<langspan_core::ObservedFile>) {
    match crate::fs::local::read_private(&path(state_dir, operation_id), 512 * 1024) {
        Ok(Some(bytes)) if bytes.is_empty() => (admission_id(first), vec![]),
        Ok(Some(bytes)) => {
            serde_json::from_slice(&bytes).unwrap_or_else(|_| (first.to_owned(), vec![]))
        }
        _ => (first.to_owned(), vec![]),
    }
}

/// Mark `operation_id` as admitted after a wait.
pub(crate) fn mark(
    state_dir: &Path,
    operation_id: &str,
    request: &str,
    revalidated: &[langspan_core::ObservedFile],
) -> Result<(), String> {
    let dir = state_dir.join(DIR);
    crate::fs::local::private_directory(&dir).map_err(|e| e.to_string())?;
    prune(&dir);
    let bytes = serde_json::to_vec(&(request, revalidated)).map_err(|e| e.to_string())?;
    crate::fs::local::replace_file(&path(state_dir, operation_id), &bytes, false)
        .map_err(|e| e.to_string())
}

const REFUSED_DIR: &str = "waited-refused";
const MAX_REFUSAL_BYTES: u64 = 64 * 1024;

fn refusal_path(state_dir: &Path, operation_id: &str) -> PathBuf {
    let name = crate::ids::sha256::hex(&crate::ids::sha256::digest(operation_id.as_bytes()));
    state_dir
        .join(REFUSED_DIR)
        .join(name.chars().take(32).collect::<String>())
}

/// Keep `reply`, the refusal a wait for `operation_id` ended in, so the same
/// call delivered again gets it back instead of the conflict that started the
/// wait (review follow-up #244). Any other reply is not kept. A failure is
/// logged; the refusal stands.
pub(crate) fn keep_refusal(
    state_dir: &Path,
    operation_id: &str,
    reply: &crate::hosts::port::Reply,
) {
    use std::io::Write;
    if !matches!(
        reply.coverage,
        "denied" | "denied_stale" | "denied_semantic"
    ) {
        return;
    }
    let body = serde_json::json!({
        "coverage": reply.coverage,
        "stdout": reply.stdout,
        "detail": reply.detail,
    })
    .to_string();
    let path = refusal_path(state_dir, operation_id);
    let kept = (|| -> Result<(), crate::Error> {
        let dir = path.parent().ok_or("no directory")?;
        crate::fs::local::private_directory(dir)?;
        prune(dir);
        let mut file = crate::fs::local::private_file(&path, true)?;
        file.set_len(0)?;
        file.write_all(body.as_bytes())?;
        Ok(())
    })();
    if let Err(why) = kept {
        crate::text::log_line::log_json(
            &serde_json::json!({"event":"wait_refusal_unkept", "detail":why.to_string()}),
        );
    }
}

/// The refusal a wait for `operation_id` ended in, if one was kept.
pub(crate) fn kept_refusal(
    state_dir: &Path,
    operation_id: &str,
) -> Option<crate::hosts::port::Reply> {
    let bytes =
        crate::fs::local::read_private(&refusal_path(state_dir, operation_id), MAX_REFUSAL_BYTES)
            .ok()??;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let coverage = match value.get("coverage")?.as_str()? {
        "denied" => "denied",
        "denied_stale" => "denied_stale",
        "denied_semantic" => "denied_semantic",
        _ => return None,
    };
    Some(crate::hosts::port::Reply {
        message_output: Vec::new(),
        stdout: value.get("stdout")?.as_str()?.to_owned(),
        coverage,
        detail: value.get("detail")?.as_str()?.to_owned(),
    })
}

pub(crate) fn prune(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten().take(10_000) {
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age > MAX_AGE);
        if old && entry.file_type().is_ok_and(|t| t.is_file()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_marked_call_observes_the_admission_asked_for_after_its_wait() {
        let state = std::env::temp_dir().join(format!("ls-waited-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        crate::fs::local::private_directory(&state).unwrap();
        assert_eq!(admission_of(&state, "op-1", "first"), "first");
        mark(&state, "op-1", &admission_id("first"), &[]).unwrap();
        crate::fs::local::private_file(&path(&state, "op-1"), false).unwrap();
        assert_eq!(admission_of(&state, "op-1", "first"), admission_id("first"));
        assert_eq!(
            admission_of(&state, "op-1", "first"),
            admission_of(&state, "op-1", "first"),
            "read twice, the same admission"
        );
        assert_eq!(admission_of(&state, "op-2", "first"), "first");
        assert_ne!(admission_id("first"), "first");
        std::fs::remove_dir_all(&state).unwrap();
    }
}
