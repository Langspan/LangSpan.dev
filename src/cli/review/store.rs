//! Owner-only local storage for review handoffs and explicitly recorded
//! concerns (`state_dir/review/<repo-key>.json`).
//!
//! Stored data is typed, size-bounded, and fail-fast on corruption. Unresolved
//! concerns always carry forward across commits, file edits, and checks until
//! a reviewer records an explicit disposition with evidence or a note.

use crate::fs::local::{read_private, replace_private};
use crate::text::clean;
use crate::text::redact::redact;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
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

fn store_location(state_dir: &Path, repo_common_dir: &Path) -> (PathBuf, String) {
    let digest = Sha256::digest(repo_common_dir.as_os_str().as_encoded_bytes());
    let mut hex = String::with_capacity(32);
    for byte in digest.iter().take(16) {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    (state_dir.join("review"), format!("{hex}.json"))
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
        format!(
            "cannot read review store {}: {error}; repair or remove the corrupt file",
            path.display()
        )
    })?;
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
    let mut store =
        load(state_dir, repo_common_dir)?.unwrap_or_else(|| empty_store(repo_common_dir));
    if store.concerns.len() + input.concerns.len() > MAX_CONCERNS {
        return Err(format!(
            "recording {} concern(s) would exceed the limit of {MAX_CONCERNS} concerns per repository",
            input.concerns.len()
        )
        .into());
    }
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

    let mut added = Vec::with_capacity(input.concerns.len());
    for raw in &input.concerns {
        let text = sanitize_text("--concern", raw)?;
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
