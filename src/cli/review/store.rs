//! Owner-only local storage for review handoffs and explicitly recorded
//! concerns (`state_dir/review/<repo-key>.json`).
//!
//! Stored data is typed, size-bounded, and fail-fast on corruption. Unresolved
//! concerns always carry forward across commits, file edits, and checks until
//! a reviewer records an explicit disposition with evidence or a note.

use crate::fs::local::{private_directory, private_file, read_private, replace_private};
use crate::text::clean;
use crate::text::redact::redact;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::path::{Path, PathBuf};

const STORE_VERSION: u32 = 1;
const MAX_STORE_BYTES: u64 = 1024 * 1024;
const MAX_TEXT_BYTES: usize = 500;
const MAX_CONCERNS: usize = 256;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct ReviewStore {
    pub(super) version: u32,
    pub(super) repo_common_dir: String,
    pub(super) next_concern_num: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) latest_handoff: Option<ReviewHandoff>,
    #[serde(default)]
    pub(super) concerns: Vec<Concern>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct ReviewHandoff {
    pub(super) recorded_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) commit_oid: Option<String>,
    pub(super) tree_oid: String,
    pub(super) rev_label: String,
    pub(super) summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) checking_for: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) unverified: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Concern {
    pub(super) id: String,
    pub(super) text: String,
    pub(super) recorded_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) recorded_commit_oid: Option<String>,
    pub(super) recorded_tree_oid: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) resolution: Option<ConcernResolution>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct ConcernResolution {
    pub(super) disposition: Disposition,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) evidence: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) note: Option<String>,
    pub(super) resolved_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) resolved_commit_oid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) resolved_tree_oid: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Disposition {
    Addressed,
    Accepted,
    Dismissed,
}

impl Disposition {
    pub(super) fn parse(value: &str) -> Result<Self, crate::Error> {
        match value {
            "addressed" => Ok(Self::Addressed),
            "accepted" => Ok(Self::Accepted),
            "dismissed" => Ok(Self::Dismissed),
            _ => Err(format!(
                "--disposition must be addressed, accepted or dismissed, not {value:?}"
            )
            .into()),
        }
    }

    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Addressed => "addressed",
            Self::Accepted => "accepted",
            Self::Dismissed => "dismissed",
        }
    }
}

pub(super) struct HandoffInput {
    pub(super) commit_oid: Option<String>,
    pub(super) tree_oid: String,
    pub(super) rev_label: String,
    pub(super) summary: String,
    pub(super) checking_for: Option<String>,
    pub(super) unverified: Option<String>,
    pub(super) concerns: Vec<String>,
    pub(super) recorded_ms: u64,
}

pub(super) struct ResolveInput {
    pub(super) concern_id: String,
    pub(super) disposition: Disposition,
    pub(super) evidence: Option<String>,
    pub(super) note: Option<String>,
    pub(super) resolved_ms: u64,
    pub(super) resolved_commit_oid: Option<String>,
    pub(super) resolved_tree_oid: Option<String>,
}

/// Cleans and redacts reviewer text, enforcing a non-empty bounded string.
pub(super) fn sanitize_text(field: &str, raw: &str) -> Result<String, crate::Error> {
    let cleaned = clean(&redact(raw), MAX_TEXT_BYTES);
    if cleaned.is_empty() {
        return Err(format!("{field} must not be empty").into());
    }
    Ok(cleaned)
}

fn store_key(repo_common_dir: &Path) -> String {
    let digest = Sha256::digest(repo_common_dir.as_os_str().as_encoded_bytes());
    let mut hex = String::with_capacity(32);
    for byte in digest.iter().take(16) {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

fn store_location(state_dir: &Path, repo_common_dir: &Path) -> (PathBuf, String) {
    let key = store_key(repo_common_dir);
    (state_dir.join("review"), format!("{key}.json"))
}

/// Acquires an exclusive owner-only per-repository lock serializing store
/// read-modify-write mutations across processes and threads.
fn lock_repo(state_dir: &Path, repo_common_dir: &Path) -> Result<File, crate::Error> {
    let dir = state_dir.join("review");
    private_directory(&dir)?;
    let lock_path = dir.join(format!("{}.lock", store_key(repo_common_dir)));
    let file = private_file(&lock_path, true)?;
    file.lock()?;
    Ok(file)
}

/// Loads the repository's review store read-only. Returns `None` when no
/// handoff has been recorded yet; fails fast if the file is unreadable or
/// malformed.
pub(super) fn load(
    state_dir: &Path,
    repo_common_dir: &Path,
) -> Result<Option<ReviewStore>, crate::Error> {
    let (dir, name) = store_location(state_dir, repo_common_dir);
    let path = dir.join(&name);
    let Some(bytes) = read_private(&path, MAX_STORE_BYTES)? else {
        return Ok(None);
    };
    let store: ReviewStore = serde_json::from_slice(&bytes).map_err(|error| {
        crate::text::newer_record(&path, &error).unwrap_or_else(|| {
            format!(
                "cannot read review store {}: {error}; repair or remove the corrupt file",
                path.display()
            )
        })
    })?;
    if store.version > STORE_VERSION {
        return Err(
            crate::text::written_by_newer(&path, &format!("version {}", store.version)).into(),
        );
    }
    if store.version != STORE_VERSION {
        return Err(format!(
            "review store {} has unsupported version {}; expected {STORE_VERSION}",
            path.display(),
            store.version
        )
        .into());
    }
    Ok(Some(store))
}

fn save(state_dir: &Path, repo_common_dir: &Path, store: &ReviewStore) -> Result<(), crate::Error> {
    let (dir, name) = store_location(state_dir, repo_common_dir);
    let bytes = serde_json::to_vec_pretty(store)?;
    if bytes.len() as u64 > MAX_STORE_BYTES {
        return Err("review store exceeds 1 MiB limit; resolve or prune older concerns".into());
    }
    replace_private(&dir, &name, &bytes)
}

fn empty_store(repo_common_dir: &Path) -> ReviewStore {
    ReviewStore {
        version: STORE_VERSION,
        repo_common_dir: repo_common_dir.to_string_lossy().into_owned(),
        next_concern_num: 1,
        latest_handoff: None,
        concerns: Vec::new(),
    }
}

/// Records a new short reviewer handoff and appends any new concerns while
/// carrying forward every previously recorded unresolved concern untouched.
pub(super) fn record_handoff(
    state_dir: &Path,
    repo_common_dir: &Path,
    input: HandoffInput,
) -> Result<(ReviewHandoff, Vec<Concern>, usize), crate::Error> {
    let summary = sanitize_text("--summary", &input.summary)?;
    let checking_for = input
        .checking_for
        .as_deref()
        .map(|text| sanitize_text("--checking-for", text))
        .transpose()?;
    let unverified = input
        .unverified
        .as_deref()
        .map(|text| sanitize_text("--unverified", text))
        .transpose()?;
    let mut cleaned_concerns = Vec::with_capacity(input.concerns.len());
    for raw in &input.concerns {
        cleaned_concerns.push(sanitize_text("--concern", raw)?);
    }

    let _lock = lock_repo(state_dir, repo_common_dir)?;
    let mut store =
        load(state_dir, repo_common_dir)?.unwrap_or_else(|| empty_store(repo_common_dir));
    if store.concerns.len() + cleaned_concerns.len() > MAX_CONCERNS {
        return Err(format!(
            "recording {} concern(s) would exceed the limit of {MAX_CONCERNS} concerns per repository",
            cleaned_concerns.len()
        )
        .into());
    }

    let mut added = Vec::with_capacity(cleaned_concerns.len());
    for text in cleaned_concerns {
        let id = format!("C{}", store.next_concern_num);
        store.next_concern_num = store.next_concern_num.saturating_add(1);
        let concern = Concern {
            id,
            text,
            recorded_ms: input.recorded_ms,
            recorded_commit_oid: input.commit_oid.clone(),
            recorded_tree_oid: input.tree_oid.clone(),
            resolution: None,
        };
        store.concerns.push(concern.clone());
        added.push(concern);
    }

    let handoff = ReviewHandoff {
        recorded_ms: input.recorded_ms,
        commit_oid: input.commit_oid,
        tree_oid: input.tree_oid,
        rev_label: clean(&input.rev_label, 128),
        summary,
        checking_for,
        unverified,
    };
    store.latest_handoff = Some(handoff.clone());
    let unresolved_total = store
        .concerns
        .iter()
        .filter(|concern| concern.resolution.is_none())
        .count();
    save(state_dir, repo_common_dir, &store)?;
    Ok((handoff, added, unresolved_total))
}

/// Marks an explicitly recorded concern resolved with a reviewer disposition
/// and non-empty evidence or note.
pub(super) fn resolve_concern(
    state_dir: &Path,
    repo_common_dir: &Path,
    input: ResolveInput,
) -> Result<Concern, crate::Error> {
    let evidence = input
        .evidence
        .as_deref()
        .map(|text| sanitize_text("--evidence", text))
        .transpose()?;
    let note = input
        .note
        .as_deref()
        .map(|text| sanitize_text("--note", text))
        .transpose()?;
    if evidence.is_none() && note.is_none() {
        return Err(
            "resolving a concern requires --evidence TEXT or --note TEXT explaining what verified or settled it"
                .into(),
        );
    }

    let _lock = lock_repo(state_dir, repo_common_dir)?;
    let Some(mut store) = load(state_dir, repo_common_dir)? else {
        return Err(format!(
            "concern {:?} was not found; no review handoff has been recorded for this repository",
            input.concern_id
        )
        .into());
    };

    let target_id = input.concern_id.trim();
    let Some(concern) = store
        .concerns
        .iter_mut()
        .find(|concern| concern.id.eq_ignore_ascii_case(target_id))
    else {
        return Err(format!(
            "concern {:?} was not found; run `langspan review` to list recorded concerns",
            input.concern_id
        )
        .into());
    };
    if let Some(existing) = &concern.resolution {
        return Err(format!(
            "concern {} is already resolved ({})",
            concern.id,
            existing.disposition.as_str()
        )
        .into());
    }
    concern.resolution = Some(ConcernResolution {
        disposition: input.disposition,
        evidence,
        note,
        resolved_ms: input.resolved_ms,
        resolved_commit_oid: input.resolved_commit_oid,
        resolved_tree_oid: input.resolved_tree_oid,
    });
    let updated = concern.clone();
    save(state_dir, repo_common_dir, &store)?;
    Ok(updated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::sync::{Arc, Barrier};

    fn scratch_state(label: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "langspan-review-store-{label}-{}-{nanos}",
            std::process::id()
        ));
        private_directory(&dir).expect("create private scratch dir");
        dir
    }

    #[test]
    fn concurrent_handoffs_and_resolutions_serialize_without_losing_updates() {
        let state_dir = scratch_state("concurrent");
        let repo_common = state_dir.join("repo.git");

        let seed_concerns: Vec<String> = (1..=6).map(|i| format!("seeded concern {i}")).collect();
        let (_, seeded, unresolved) = record_handoff(
            &state_dir,
            &repo_common,
            HandoffInput {
                commit_oid: Some("1111111111111111111111111111111111111111".to_string()),
                tree_oid: "2222222222222222222222222222222222222222".to_string(),
                rev_label: "HEAD".to_string(),
                summary: "seed handoff".to_string(),
                checking_for: None,
                unverified: None,
                concerns: seed_concerns,
                recorded_ms: 1_000,
            },
        )
        .expect("seed handoff");
        assert_eq!(seeded.len(), 6);
        assert_eq!(unresolved, 6);

        let total_threads = 6 + 6 + 2;
        let barrier = Arc::new(Barrier::new(total_threads));
        let mut handles = Vec::with_capacity(total_threads);

        for idx in 0..6usize {
            let state = state_dir.clone();
            let repo = repo_common.clone();
            let barrier = Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                record_handoff(
                    &state,
                    &repo,
                    HandoffInput {
                        commit_oid: Some(format!("{idx:040x}")),
                        tree_oid: format!("{:040x}", idx + 100),
                        rev_label: format!("rev-{idx}"),
                        summary: format!("concurrent reviewer {idx}"),
                        checking_for: None,
                        unverified: None,
                        concerns: vec![format!("writer-{idx}-a"), format!("writer-{idx}-b")],
                        recorded_ms: 2_000 + idx as u64,
                    },
                )
                .map(|_| true)
            }));
        }

        for cid in 1..=6usize {
            let state = state_dir.clone();
            let repo = repo_common.clone();
            let barrier = Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                resolve_concern(
                    &state,
                    &repo,
                    ResolveInput {
                        concern_id: format!("C{cid}"),
                        disposition: Disposition::Addressed,
                        evidence: Some(format!("verified C{cid}")),
                        note: None,
                        resolved_ms: 3_000 + cid as u64,
                        resolved_commit_oid: None,
                        resolved_tree_oid: None,
                    },
                )
                .map(|_| true)
            }));
        }

        for extra in 0..2usize {
            let state = state_dir.clone();
            let repo = repo_common.clone();
            let barrier = Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                resolve_concern(
                    &state,
                    &repo,
                    ResolveInput {
                        concern_id: "C1".to_string(),
                        disposition: Disposition::Dismissed,
                        evidence: None,
                        note: Some(format!("contender {extra}")),
                        resolved_ms: 4_000 + extra as u64,
                        resolved_commit_oid: None,
                        resolved_tree_oid: None,
                    },
                )
                .map(|_| true)
            }));
        }

        let mut results = Vec::with_capacity(handles.len());
        for handle in handles {
            results.push(handle.join().expect("worker thread panicked"));
        }

        for (idx, res) in results[0..6].iter().enumerate() {
            assert!(res.is_ok(), "handoff thread {idx} failed: {res:?}");
        }
        for (offset, res) in results[7..12].iter().enumerate() {
            assert!(res.is_ok(), "resolver C{} failed: {res:?}", offset + 2);
        }
        let c1_results = [&results[6], &results[12], &results[13]];
        let c1_ok = c1_results.iter().filter(|r| r.is_ok()).count();
        assert_eq!(c1_ok, 1, "expected exactly one C1 winner: {c1_results:?}");
        for res in c1_results {
            if let Err(err) = res {
                assert!(
                    err.to_string().contains("already resolved"),
                    "unexpected C1 contention error: {err}"
                );
            }
        }

        let final_store = load(&state_dir, &repo_common)
            .expect("load final store")
            .expect("store exists");
        assert_eq!(final_store.concerns.len(), 18);
        assert_eq!(final_store.next_concern_num, 19);

        let ids: BTreeSet<&str> = final_store.concerns.iter().map(|c| c.id.as_str()).collect();
        let expected_ids: BTreeSet<String> = (1..=18).map(|i| format!("C{i}")).collect();
        assert_eq!(
            ids.into_iter().map(str::to_string).collect::<BTreeSet<_>>(),
            expected_ids,
            "every concern ID C1..=C18 must be uniquely assigned"
        );

        let texts: BTreeSet<&str> = final_store
            .concerns
            .iter()
            .map(|c| c.text.as_str())
            .collect();
        for idx in 0..6usize {
            assert!(texts.contains(format!("writer-{idx}-a").as_str()));
            assert!(texts.contains(format!("writer-{idx}-b").as_str()));
        }

        let resolved_ids: BTreeSet<&str> = final_store
            .concerns
            .iter()
            .filter(|c| c.resolution.is_some())
            .map(|c| c.id.as_str())
            .collect();
        assert_eq!(
            resolved_ids,
            BTreeSet::from(["C1", "C2", "C3", "C4", "C5", "C6"]),
            "all six seeded dispositions must survive concurrent handoffs"
        );

        let _ = std::fs::remove_dir_all(&state_dir);
    }

    #[test]
    fn a_review_store_from_a_newer_build_is_refused_naming_the_file() {
        let state_dir = scratch_state("newer");
        let repo_common = state_dir.join("repo.git");
        let (dir, name) = store_location(&state_dir, &repo_common);
        let shown = dir.join(&name).display().to_string();
        for (bytes, unknown) in [
            (
                &br#"{"version":1,"repo_common_dir":"r","next_concern_num":1,"from_the_future":1}"#
                    [..],
                "from_the_future",
            ),
            (
                &br#"{"version":2,"repo_common_dir":"r","next_concern_num":1}"#[..],
                "version 2",
            ),
        ] {
            replace_private(&dir, &name, bytes).unwrap();
            assert_eq!(
                load(&state_dir, &repo_common).unwrap_err().to_string(),
                format!(
                    "{shown} was written by a newer LangSpan (`{unknown}` is unknown to this build); upgrade, or move {shown} aside"
                )
            );
        }
        std::fs::remove_dir_all(state_dir).unwrap();
    }
}
