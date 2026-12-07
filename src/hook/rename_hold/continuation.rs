use super::{PeerCallers, Renamed, Reply, Session, wire_id};
use crate::{local, sha256};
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
                    && crate::file_state::file_state(session.root, &file.path).as_ref()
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
    let bytes = local::read_private(&state.join(RECEIPTS).join(request), 64 * 1024).ok()??;
    let (stdout, detail) = serde_json::from_slice(&bytes).ok()?;
    Some(Reply {
        stdout,
        detail,
        coverage: "held_rename",
        message_output: Vec::new(),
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
}
