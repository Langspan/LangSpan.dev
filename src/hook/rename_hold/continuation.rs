use super::{PeerCallers, Renamed, Reply, Session, wire_id};
use crate::{fs::local, ids::sha256};
use langspan_core::ObservedFile;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path, time::Instant};

const MARKS: &str = "rename-continuations";
const RECEIPTS: &str = "rename-receipts";

pub(super) struct Binding {
    slot: String,
    digest: String,
}

#[derive(Serialize, Deserialize)]
struct Warning {
    request_id: String,
    digest: String,
    recorded_ms: u64,
}

impl Binding {
    pub(super) fn for_write(
        session: &Session<'_>,
        keys: &[String],
        (input, base): (&str, &[ObservedFile]),
        held: &[&Renamed],
        callers: &[PeerCallers],
        deadline: Instant,
    ) -> Option<Self> {
        if !keys.iter().eq(base.iter().map(|file| &file.path))
            || !base.iter().all(|file| {
                Instant::now() < deadline
                    && crate::fs::file_state::file_state(session.root, &file.path).as_ref()
                        == Some(&file.state)
            })
        {
            return None;
        }
        let git = crate::git::identity(session.root, deadline).ok()?;
        let slot = wire_id(
            "rename-targets",
            &[
                git.common_dir.to_str()?,
                session.root.canonicalize().ok()?.to_str()?,
                &session.config.workspace_id,
                &serde_json::to_string(keys).ok()?,
            ],
        );
        let mut versions = BTreeMap::new();
        for caller in callers {
            let files = versions
                .entry(&caller.worktree)
                .or_insert_with(BTreeMap::new);
            for path in &caller.paths {
                if let std::collections::btree_map::Entry::Vacant(entry) = files.entry(path) {
                    let (digest, _) = crate::git::observer::regular_content(
                        Path::new(&caller.worktree),
                        path,
                        langspan_graph::MAX_SOURCE_BYTES,
                        deadline,
                    )?;
                    entry.insert(digest);
                }
            }
        }
        let mut callers = callers.to_vec();
        for caller in &mut callers {
            caller.unconfirmed = false;
        }
        let names: Vec<_> = held.iter().map(|r| (&r.path, &r.name, &r.to)).collect();
        let bytes = serde_json::to_vec(&(&slot, input, base, names, callers, versions)).ok()?;
        Some(Self {
            slot,
            digest: sha256::hex(&sha256::digest(&bytes)),
        })
    }

    pub(super) fn continues(&self, state: &Path, operation: &str, request: &str) -> Option<String> {
        let dir = state.join(MARKS);
        let bytes = local::read_private(&dir.join(&self.slot), 1024).ok()??;
        let earlier: Warning = serde_json::from_slice(&bytes).ok()?;
        let age = crate::shell::now_ms().checked_sub(earlier.recorded_ms)?;
        if age >= 86_400_000 || earlier.request_id == request || earlier.digest != self.digest {
            return None;
        }
        local::replace_private(&dir, operation, &bytes).ok()?;
        Some(earlier.request_id)
    }
    pub(super) fn record(self, state: &Path, request: &str) -> Result<(), crate::Error> {
        let dir = state.join(MARKS);
        super::super::wait::prune(&dir);
        let warning = Warning {
            request_id: request.to_owned(),
            digest: self.digest,
            recorded_ms: crate::shell::now_ms(),
        };
        local::replace_private(&dir, &self.slot, &serde_json::to_vec(&warning)?)
    }
}

pub(super) fn replay(state: &Path, request: &str) -> Option<Reply> {
    let dir = state.join(RECEIPTS);
    super::super::wait::prune(&dir);
    let bytes = local::read_private(&dir.join(request), 64 * 1024).ok()??;
    let (stdout, detail): (String, String) = serde_json::from_slice(&bytes).ok()?;
    Some(Reply {
        stdout,
        ..Reply::none("held_rename", detail)
    })
}

pub(super) fn save_refusal(
    state: &Path,
    receipt_id: &str,
    reply: &Reply,
) -> Result<bool, crate::Error> {
    let receipt = serde_json::to_vec(&(&reply.stdout, &reply.detail))?;
    let dir = state.join(RECEIPTS);
    local::private_directory(&dir)?;
    super::super::wait::prune(&dir);
    Ok(local::prepare_file(&dir.join(receipt_id), &receipt)?.publish_once()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_deliveries_keep_one_complete_original_reply() {
        let state = std::env::temp_dir().join(format!("ls-rename-reply-{}", std::process::id()));
        local::private_directory(&state).unwrap();
        let barrier = std::sync::Barrier::new(2);
        let publish = |name: &str| {
            let reply = Reply::none("held_rename", name);
            barrier.wait();
            save_refusal(&state, "same-request", &reply).unwrap()
        };
        std::thread::scope(|threads| {
            let first = threads.spawn(|| publish("first"));
            let second = publish("second");
            let first = first.join().unwrap();
            assert_ne!(first, second);
            let kept = replay(&state, "same-request").unwrap();
            assert_eq!(kept.detail, if first { "first" } else { "second" });
        });
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn receipts_and_temporary_files_older_than_a_day_are_removed() {
        let state = std::env::temp_dir().join(format!("ls-rename-receipts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        local::private_directory(&state).unwrap();
        let reply = Reply::none("held_rename", "kept");
        assert!(save_refusal(&state, "fresh", &reply).unwrap());
        assert!(save_refusal(&state, "stale", &reply).unwrap());
        let dir = state.join(RECEIPTS);
        let stale = dir.join("stale");
        let leftover = dir.join(".stale.tmp-1-1");
        let young = dir.join(".fresh.tmp-1-2");
        std::fs::write(&leftover, b"partial").unwrap();
        std::fs::write(&young, b"partial").unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(25 * 3600);
        std::fs::File::options()
            .write(true)
            .open(&stale)
            .unwrap()
            .set_modified(old)
            .unwrap();
        std::fs::File::options()
            .write(true)
            .open(&leftover)
            .unwrap()
            .set_modified(old)
            .unwrap();
        assert!(save_refusal(&state, "newer", &reply).unwrap());
        assert!(dir.join("fresh").is_file(), "a receipt from today stays");
        assert!(dir.join("newer").is_file(), "the receipt just saved stays");
        assert!(young.is_file(), "a temporary file from today stays");
        assert!(!stale.exists(), "a receipt older than a day is removed");
        assert!(
            !leftover.exists(),
            "a temporary file older than a day is removed"
        );
        assert_eq!(replay(&state, "fresh").unwrap().detail, "kept");
        assert!(replay(&state, "stale").is_none());
        std::fs::remove_dir_all(state).unwrap();
    }
}
