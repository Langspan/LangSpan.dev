use std::collections::{BTreeMap, BTreeSet};

use crate::{
    CoreError, DEFAULT_PATH_HOPS, Lease, LeaseStatus, ObservedFile, State, error, validate_id,
    validate_observed_file,
};

pub(crate) fn is_zero(value: &u32) -> bool {
    *value == 0
}

pub(crate) fn is_zero_u64(value: &u64) -> bool {
    *value == 0
}

pub(crate) fn is_false(value: &bool) -> bool {
    !*value
}

pub(crate) fn one() -> u32 {
    1
}

pub(crate) fn default_path_hops() -> u32 {
    DEFAULT_PATH_HOPS
}

pub(crate) fn is_one(value: &u32) -> bool {
    *value == 1
}

/// FNV-1a, 64 bits. It only tells one briefing from the next for the same
/// session; a collision would withhold one repeat briefing and nothing else.
pub(crate) fn fingerprint(text: &str) -> String {
    format!("{:016x}", fingerprint_u64(text))
}

pub(crate) fn fingerprint_u64(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

pub(crate) fn validate_known_workspace(state: &State, workspace_id: &str) -> Result<(), CoreError> {
    validate_id(workspace_id, "workspace ID")?;
    if !state.workspaces.contains_key(workspace_id) {
        return Err(error(
            "workspace_not_found",
            "Workspace is not registered; register it first",
        ));
    }
    Ok(())
}

/// Workspaces whose sessions belong to the same repository as `workspace_id`:
/// itself, and any the observer placed in the same repository.
pub(crate) fn related_workspace(state: &State, workspace_id: &str, other: &str) -> bool {
    if workspace_id == other {
        return true;
    }
    let repository = |id: &str| state.workspace_git.get(id).map(|git| &git.repository_id);
    repository(workspace_id).is_some() && repository(workspace_id) == repository(other)
}

pub(crate) fn normalized_files(files: &[ObservedFile]) -> Result<Vec<ObservedFile>, CoreError> {
    normalized_within(files, 64)
}

pub(crate) fn normalized_within(
    files: &[ObservedFile],
    most: usize,
) -> Result<Vec<ObservedFile>, CoreError> {
    let mut unique = BTreeMap::new();
    for file in files {
        validate_observed_file(&file.path, &file.state)?;
        if unique
            .insert(file.path.clone(), file.state.clone())
            .is_some()
        {
            return Err(error(
                "invalid_path",
                "Each observed file version may be named once",
            ));
        }
        if unique.len() > most {
            return Err(error(
                "too_many_paths",
                "A command can name at most 64 file versions",
            ));
        }
    }
    Ok(unique
        .into_iter()
        .map(|(path, state)| ObservedFile { path, state })
        .collect())
}

pub fn live_lease(state: &State, lease: &Lease, now_ms: u64) -> bool {
    lease.status == LeaseStatus::Active
        && lease.generation == state.generation
        && (lease.expires_at_ms > now_ms || state.permission_holds.contains_key(&lease.lease_id))
}

/// The paths each session holds by a live lease.
pub(crate) fn held_paths(state: &State, now_ms: u64) -> BTreeMap<&str, BTreeSet<&str>> {
    let mut held: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for lease in state.leases.values() {
        if live_lease(state, lease, now_ms) {
            held.entry(&lease.session_id)
                .or_default()
                .extend(lease.paths.iter().map(String::as_str));
        }
    }
    held
}

pub(crate) fn take_all<T: Default>(value: &mut T) -> T {
    core::mem::take(value)
}
