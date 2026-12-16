//! Admission: leases, regions, stale source, conflicts and refusals. Their
//! record types and rules, and the `decide_checked` and `apply` arms of
//! their commands and events, which call these functions. Coordination
//! policies are in `policy.rs`.

// The arm functions take what the arm's pattern bound, as bound (`&String`,
// `&Vec<_>`), so that each body moved out of the match unchanged.
#![allow(clippy::ptr_arg)]

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{
    Command, CoreError, Decision, Event, MAX_KNOWN, Outcome, PresenceKind, REFUSAL_PATHS, Rebased,
    RefusalKind, Session, SessionId, State, ToolIdentity, UnitKey, WorkspaceId, activity_mut,
    current_session, error, interface_hold, is_hex_digest, known_session, known_versions,
    last_peer_edit, lines, look, normalized_files, normalized_paths, policy, presence_setting,
    recent, status_line, validate::ensure, validate_batch, validate_canonical_paths, validate_id,
    validate_known_workspace, validate_tool_identity, wrote_since_boundary,
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Lease {
    pub lease_id: String,
    pub session_id: String,
    pub workspace_id: String,
    pub paths: Vec<String>,
    pub generation: u64,
    pub expires_at_ms: u64,
    pub status: LeaseStatus,
    #[serde(default, skip_serializing_if = "crate::is_false")]
    pub exclusive_files: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<ToolIdentity>,
    /// Admitted paths whose source version could not be compared with what
    /// the session last read, because no read of them was recorded. The
    /// admission is not evidence that the session's view of them is current.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub base_unknown: Vec<String>,
    /// Where in each file the edit was located. A path with no entry is held
    /// whole, which is also how a lease recorded before regions replays.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub regions: Vec<PathRegions>,
    /// The new names of the renames it admits, held with its regions, so a
    /// peer cannot edit a definition under the name it is about to take.
    /// Capability `versioned_keys`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub renamed_to: Vec<UnitKey>,
    /// The peer changes a stale write was admitted over, because the
    /// conflict table says they commute. Capability `composition_table`.
    #[serde(
        rename = "rebased_over",
        default,
        skip_serializing_if = "Vec::is_empty"
    )]
    pub rebased: Vec<Rebased>,
}

/// Part of one file an edit was located in, by the hook, from the file as it
/// was on disk. Lines are one-based and inclusive.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Region {
    /// A definition found by the source parser. `key` is its name and the
    /// names of the definitions enclosing it, outermost first. `digest` is
    /// the SHA-256 of the definition's text with line endings and trailing
    /// whitespace normalized: the symbol's own version. The lines say where it
    /// was, for people; admission compares keys, not lines.
    Symbol {
        key: Vec<String>,
        digest: String,
        start_line: u32,
        end_line: u32,
    },
    /// A line range, for a file whose language is not parsed. Comparable only
    /// with ranges located in the same version of the file.
    Lines { start_line: u32, end_line: u32 },
}

/// The regions of one admitted path and the version of the file (`digest`,
/// SHA-256 of its bytes) they were located in.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PathRegions {
    pub path: String,
    pub digest: String,
    pub regions: Vec<Region>,
}

/// One-based, inclusive.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub struct LineRange {
    pub start_line: u32,
    pub end_line: u32,
}

/// Lines of `path` that session `session_id` wrote `age_ms` ago and that an
/// edit would change, numbered in the file as it is now; `lines` is empty
/// when they could not be placed in it. The hook finds them in the line
/// journal ([ADR 0028](../../../docs/adr/0028-line-ownership.md)).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WrittenLines {
    pub path: String,
    pub session_id: String,
    pub lines: Vec<LineRange>,
    pub age_ms: u64,
}

/// At most this many written-lines entries in one admission.
pub const MAX_WRITTEN: usize = 64;
/// Line ranges per entry, at most.
pub const MAX_WRITTEN_RANGES: usize = 32;
/// Another session's lines count this long after it wrote them.
pub const LINE_HORIZON_MS: u64 = 30 * 60 * 1000;

/// At most this many regions in one admission, over all its paths.
pub const MAX_REGIONS: usize = 64;
/// No region line beyond this: far past the line count of a 1 MiB file.
pub const MAX_REGION_LINE: u32 = 2_000_000;
/// A symbol key names at most this many nested definitions.
pub const MAX_KEY_DEPTH: usize = 8;
const MAX_KEY_NAME_BYTES: usize = 128;

/// A file version as an adapter saw it on disk.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ObservedFile {
    pub path: String,
    pub state: FileState,
}

/// How a session came to know a file version.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SourceOrigin {
    /// The host reported that the session read the file.
    Read,
    /// The host reported that the session's own write succeeded.
    Write,
    /// The session was refused an edit and told the file had changed. It has
    /// been informed of this version; it has not necessarily read it.
    Refused,
    /// The session was about to edit a file it had no recorded version of,
    /// on a host that reports no reads (Codex). This is the file as it was on
    /// disk at that moment, so later edits are compared with it. The session
    /// has not necessarily read it ([ADR 0027](../../../docs/adr/0027-turn-and-batch-events.md)).
    Snapshot,
}

/// The version of a file a session last read or wrote. `at_ms` is zero for a
/// version carried over from an earlier daemon generation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct KnownVersion {
    pub path: String,
    pub state: FileState,
    pub at_ms: u64,
}

/// A file whose version on disk differs from the one the session last read.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StaleFile {
    pub path: String,
    pub read: FileState,
    pub current: FileState,
    /// The other session in this workspace that most recently reported
    /// editing the path, when there is one. A correlation, not proof.
    pub changed_by: Option<String>,
}

/// A file the asking session read that a peer has since reported editing.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StaleRead {
    pub path: String,
    pub session_id: String,
    pub age_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LeaseStatus {
    Active,
    Completed,
    Expired,
    Invalidated,
}

/// What the host reported about a tool call after it ran.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ToolResult {
    Succeeded,
    Failed,
    Interrupted,
}

/// How an observation relates to the admission it names, judged when the
/// observation is recorded. `Expired` and `Invalidated` are late observations.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LeaseRelation {
    Current,
    Completed,
    Expired,
    Invalidated,
    NotAdmitted,
    /// The reported paths include a resource that the named admission did not
    /// cover. This classification takes precedence over the lease's age.
    ScopeMismatch,
    /// The reported tool identity does not match the named admission. A legacy
    /// observation cannot bypass the input check on a typed admission.
    InputMismatch,
}

/// Evidence of a reported tool result. It is never authority: recording it does
/// not grant, renew, complete or reactivate any admission.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    pub observation_id: String,
    pub session_id: String,
    pub workspace_id: String,
    pub operation_id: String,
    pub source: String,
    pub tool: String,
    pub paths: Vec<String>,
    pub result: ToolResult,
    pub lease_id: Option<String>,
    pub lease_relation: LeaseRelation,
    pub concurrent_holders: Vec<Conflict>,
    pub observed_at_ms: u64,
    pub generation: u64,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    #[default]
    Regular,
    Symlink,
}

impl FileKind {
    fn is_regular(&self) -> bool {
        *self == Self::Regular
    }
}

/// A successfully observed file state. Read failures are not `Missing`; adapters
/// report them as incomplete scans without inventing a deletion observation.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum FileState {
    Missing,
    Present {
        digest: String,
        #[serde(default, skip_serializing_if = "FileKind::is_regular")]
        kind: FileKind,
    },
}

// As with Command::Status, use an empty struct for strict unit-variant decoding.
#[derive(Deserialize)]
#[serde(
    remote = "FileState",
    tag = "type",
    rename_all = "snake_case",
    deny_unknown_fields
)]
enum FileStateWire {
    Missing {},
    Present {
        digest: String,
        #[serde(default)]
        kind: FileKind,
    },
}

impl<'de> Deserialize<'de> for FileState {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        FileStateWire::deserialize(deserializer)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Conflict {
    #[serde(default, skip_serializing_if = "crate::is_false")]
    pub exclusive_files: bool,
    pub lease_id: String,
    pub session_id: String,
    pub paths: Vec<String>,
    /// The holder's regions in the conflicting paths it holds by region. A
    /// conflicting path missing here is held whole.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub regions: Vec<PathRegions>,
}

/// Supplied files whose version differs from the one the session last read
/// or wrote. A file the session has no recorded version of is not stale: it
/// is unknown, and reported as such on the admission.
///
/// `expected` is what the agent says it read (a hookless host, issue #37);
/// it stands in for the recorded version, unless the session was already
/// told the version now on disk, as a stale refusal records, so the retry
/// passes.
fn stale_files(
    state: &State,
    session: &Session,
    base: &[ObservedFile],
    expected: &[ObservedFile],
) -> Vec<StaleFile> {
    let known = known_versions(state, &session.session_id);
    base.iter()
        .filter_map(|file| {
            let recorded = known.iter().find(|version| version.path == file.path);
            let claimed = expected.iter().find(|claim| claim.path == file.path);
            let (read, at_ms) = match (recorded, claimed) {
                (Some(version), _) if version.state == file.state => return None,
                (version, Some(claim)) => (&claim.state, version.map_or(0, |v| v.at_ms)),
                (Some(version), None) => (&version.state, version.at_ms),
                (None, None) => return None,
            };
            (*read != file.state).then(|| StaleFile {
                path: file.path.clone(),
                read: read.clone(),
                current: file.state.clone(),
                changed_by: last_peer_edit(
                    state,
                    &SessionId::from(session.session_id.as_str()),
                    &WorkspaceId::from(session.workspace_id.as_str()),
                    &file.path,
                    at_ms,
                )
                .filter(|(peer, _)| {
                    known_versions(state, peer)
                        .iter()
                        .find(|known| known.path == file.path)
                        .is_none_or(|known| known.state == file.state)
                })
                .map(|(id, _)| id.to_owned()),
            })
        })
        .collect()
}

pub(crate) struct ObservationInput<'a> {
    pub(crate) session_id: &'a str,
    pub(crate) operation_id: &'a str,
    pub(crate) source: &'a str,
    pub(crate) tool: &'a str,
    pub(crate) paths: &'a [String],
    pub(crate) result: ToolResult,
    pub(crate) lease_id: Option<&'a str>,
    pub(crate) operation: Option<&'a ToolIdentity>,
}

pub(crate) fn decide_observation(
    state: &State,
    input: ObservationInput<'_>,
    request_id: &str,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    let session = known_session(state, input.session_id)?;
    if let Some(operation) = input.operation {
        validate_tool_identity(operation)?;
    } else {
        validate_id(input.operation_id, "operation ID")?;
        validate_id(input.source, "observation source")?;
        validate_id(input.tool, "tool name")?;
    }
    let paths = normalized_paths(input.paths)?;
    let mut scope: BTreeSet<String> = paths.iter().cloned().collect();
    let lease = match input.lease_id {
        Some(id) => {
            validate_id(id, "lease ID")?;
            state.leases.get(id)
        }
        None => None,
    };
    let lease_relation = match lease {
        None => LeaseRelation::NotAdmitted,
        Some(lease) => {
            ensure(
                lease.session_id == input.session_id,
                "not_holder",
                "An observation can name only its own session's admission",
            )?;
            scope.extend(lease.paths.iter().cloned());
            if lease.operation.as_ref() != input.operation {
                LeaseRelation::InputMismatch
            } else if paths
                .iter()
                .any(|path| lease.paths.binary_search(path).is_err())
            {
                LeaseRelation::ScopeMismatch
            } else {
                lease_relation(state, lease, now_ms)
            }
        }
    };
    let scope: Vec<String> = scope.into_iter().collect();
    let held = lease
        .map(|lease| (lease.regions.as_slice(), lease.renamed_to.as_slice()))
        .unwrap_or_default();
    let concurrent_holders = conflicts(state, &session.workspace_id, &scope, held, now_ms)
        .into_iter()
        .filter(|holder| input.lease_id != Some(holder.lease_id.as_str()))
        .collect();
    let observation = Observation {
        observation_id: request_id.into(),
        session_id: input.session_id.into(),
        workspace_id: session.workspace_id.clone(),
        operation_id: input.operation_id.into(),
        source: input.source.into(),
        tool: input.tool.into(),
        paths,
        result: input.result,
        lease_id: input.lease_id.map(str::to_owned),
        lease_relation,
        concurrent_holders,
        observed_at_ms: now_ms,
        generation: state.generation,
    };
    Ok(Decision {
        events: vec![Event::OperationObserved {
            observation: observation.clone(),
        }],
        outcome: Outcome::Observed { observation },
    })
}

/// The regions of `regions` that name the version `base` gives for their
/// path. Regions are trusted only for the version the hook saw on disk when
/// it asked; any other path is held whole.
fn trusted_regions<'a>(
    regions: &[PathRegions],
    paths: &[String],
    base: impl Iterator<Item = &'a ObservedFile> + Clone,
) -> Result<Vec<PathRegions>, CoreError> {
    Ok(normalized_regions(regions, paths)?
        .into_iter()
        .filter(|located| {
            base.clone().any(|file| {
                file.path == located.path
                    && matches!(&file.state, FileState::Present { digest, .. } if *digest == located.digest)
            })
        })
        .collect())
}

/// The current admissions an admission of `paths` by `session_id` would
/// meet. A host's tool call is never held back by an earlier tool call of
/// the same session.
fn holders_of(
    state: &State,
    session_id: &SessionId,
    workspace_id: &WorkspaceId,
    paths: &[String],
    held: (&[PathRegions], &[UnitKey]),
    tool_call: bool,
    now_ms: u64,
) -> Vec<Conflict> {
    conflicts(state, workspace_id.as_str(), paths, held, now_ms)
        .into_iter()
        .filter(|holder| {
            !(tool_call
                && holder.session_id == session_id.as_str()
                && state
                    .leases
                    .get(&holder.lease_id)
                    .is_some_and(|lease| lease.operation.is_some()))
        })
        .collect()
}

fn conflicts(
    state: &State,
    workspace_id: &str,
    paths: &[String],
    (regions, renamed_to): (&[PathRegions], &[UnitKey]),
    now_ms: u64,
) -> Vec<Conflict> {
    let located = |list: &'_ [PathRegions], path: &str| -> Option<PathRegions> {
        list.iter().find(|entry| entry.path == path).cloned()
    };
    let held = |list: &'_ [PathRegions], renamed: &[UnitKey], path: &str| {
        located(list, path).map(|mut entry| {
            entry
                .regions
                .extend(renamed.iter().filter_map(|key| match key {
                    UnitKey::Symbol { path: at, symbol } if at == path => Some(Region::Symbol {
                        key: symbol.clone(),
                        digest: String::new(),
                        start_line: 0,
                        end_line: 0,
                    }),
                    _ => None,
                }));
            entry
        })
    };
    state
        .leases
        .values()
        .filter_map(|lease| {
            if lease.status != LeaseStatus::Active
                || lease.generation != state.generation
                || lease.expires_at_ms <= now_ms
                || lease.workspace_id != workspace_id
            {
                return None;
            }
            let intersection: Vec<_> = paths
                .iter()
                .filter(|path| lease.paths.binary_search(path).is_ok())
                .filter(|path| {
                    lease.exclusive_files
                        || !separate(
                            held(regions, renamed_to, path).as_ref(),
                            held(&lease.regions, &lease.renamed_to, path).as_ref(),
                        )
                })
                .cloned()
                .collect();
            if intersection.is_empty() {
                None
            } else {
                Some(Conflict {
                    exclusive_files: lease.exclusive_files,
                    lease_id: lease.lease_id.clone(),
                    session_id: lease.session_id.clone(),
                    regions: intersection
                        .iter()
                        .filter_map(|path| located(&lease.regions, path))
                        .collect(),
                    paths: intersection,
                })
            }
        })
        .collect()
}

pub fn disjoint_holders(holders: &[Conflict], regions: &[PathRegions]) -> bool {
    holders.iter().all(|holder| {
        holder.paths.iter().all(|path| {
            separate(
                regions.iter().find(|r| &r.path == path),
                holder.regions.iter().find(|r| &r.path == path),
            )
        })
    })
}

/// True only when two edits of one path cannot touch the same code: both were
/// located, and either they name different symbols, neither inside the other,
/// or they name disjoint line ranges of the same version of the file. Every
/// other case, including a whole-file edit on either side and a mix of
/// symbols and lines, is a conflict as before regions existed.
fn separate(ours: Option<&PathRegions>, theirs: Option<&PathRegions>) -> bool {
    let (Some(ours), Some(theirs)) = (ours, theirs) else {
        return false;
    };
    ours.regions.iter().all(|a| {
        theirs.regions.iter().all(|b| match (a, b) {
            (Region::Symbol { key: a, .. }, Region::Symbol { key: b, .. }) => {
                !(a.starts_with(b) || b.starts_with(a))
            }
            (
                Region::Lines {
                    start_line: a_start,
                    end_line: a_end,
                },
                Region::Lines {
                    start_line: b_start,
                    end_line: b_end,
                },
            ) => ours.digest == theirs.digest && (a_end < b_start || b_end < a_start),
            _ => false,
        })
    })
}

/// A symbol key: 1 to `MAX_KEY_DEPTH` names of 1 to 128 bytes without
/// control characters (ADR 0012).
pub(crate) fn valid_symbol_key(key: &[String]) -> bool {
    !key.is_empty()
        && key.len() <= MAX_KEY_DEPTH
        && key.iter().all(|name| {
            !name.is_empty()
                && name.len() <= MAX_KEY_NAME_BYTES
                && !name.chars().any(char::is_control)
        })
}

/// Validate regions against the admitted (normalized) paths and return them
/// with each path's regions sorted and deduplicated.
fn normalized_regions(
    regions: &[PathRegions],
    paths: &[String],
) -> Result<Vec<PathRegions>, CoreError> {
    let check = |ok: bool, message: &str| ensure(ok, "invalid_regions", message);
    let mut seen = BTreeSet::new();
    let mut total = 0;
    let mut normalized = Vec::with_capacity(regions.len());
    for located in regions {
        check(
            paths.binary_search(&located.path).is_ok(),
            "Regions name a path this admission does not request",
        )?;
        check(
            seen.insert(located.path.as_str()),
            "Each path's regions may be given once",
        )?;
        check(
            is_hex_digest(&located.digest, 64),
            "A file version digest must contain exactly 64 hexadecimal characters",
        )?;
        check(
            !located.regions.is_empty(),
            "Give at least one region, or leave the path out to hold it whole",
        )?;
        let symbols = located
            .regions
            .iter()
            .filter(|region| matches!(region, Region::Symbol { .. }))
            .count();
        check(
            symbols == 0 || symbols == located.regions.len(),
            "One path's regions are all symbols or all line ranges",
        )?;
        for region in &located.regions {
            let (start_line, end_line) = match region {
                Region::Symbol {
                    key,
                    digest,
                    start_line,
                    end_line,
                } => {
                    check(
                        valid_symbol_key(key),
                        "A symbol key is 1 to 8 names of 1 to 128 bytes without control characters",
                    )?;
                    check(
                        is_hex_digest(digest, 64),
                        "A symbol digest must contain exactly 64 hexadecimal characters",
                    )?;
                    (*start_line, *end_line)
                }
                Region::Lines {
                    start_line,
                    end_line,
                } => (*start_line, *end_line),
            };
            check(
                start_line > 0 && start_line <= end_line && end_line <= MAX_REGION_LINE,
                "Region lines are one-based, ordered and at most 2000000",
            )?;
        }
        let mut sorted = located.regions.clone();
        sorted.sort();
        sorted.dedup();
        total += sorted.len();
        check(
            total <= MAX_REGIONS,
            "An admission can name at most 64 distinct regions; leave paths out to hold them whole",
        )?;
        normalized.push(PathRegions {
            path: located.path.clone(),
            digest: located.digest.clone(),
            regions: sorted,
        });
    }
    normalized.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(normalized)
}

pub(crate) fn lease_relation(state: &State, lease: &Lease, now_ms: u64) -> LeaseRelation {
    match lease.status {
        LeaseStatus::Completed => LeaseRelation::Completed,
        LeaseStatus::Invalidated => LeaseRelation::Invalidated,
        _ if lease.generation != state.generation => LeaseRelation::Invalidated,
        LeaseStatus::Expired => LeaseRelation::Expired,
        LeaseStatus::Active if lease.expires_at_ms <= now_ms => LeaseRelation::Expired,
        LeaseStatus::Active => LeaseRelation::Current,
    }
}

#[derive(Default)]
struct AdmitArgs<'a> {
    revalidated_from: &'a [ObservedFile],
    session_id: &'a str,
    paths: &'a [String],
    ttl_ms: u64,
    operation: Option<ToolIdentity>,
    base: Option<Vec<ObservedFile>>,
    expected: &'a [ObservedFile],
    regions: &'a [PathRegions],
    overwrites: &'a [WrittenLines],
    keys: &'a [crate::KeyedWrite],
    called: &'a [String],
    whole_file: &'a [String],
    exclusive_files: bool,
    git_ignored: Option<&'a [String]>,
}

fn parse_admit(command: &Command) -> Result<AdmitArgs<'_>, CoreError> {
    match command {
        Command::Admit {
            session_id,
            paths,
            ttl_ms,
        } => Ok(AdmitArgs {
            session_id,
            paths,
            ttl_ms: *ttl_ms,
            ..Default::default()
        }),
        Command::AdmitExpected {
            session_id,
            paths,
            ttl_ms,
            base,
            expected,
        } => Ok(AdmitArgs {
            session_id,
            paths,
            ttl_ms: *ttl_ms,
            base: Some(normalized_files(base)?),
            expected,
            ..Default::default()
        }),
        Command::AdmitTool {
            session_id,
            paths,
            ttl_ms,
            operation,
            base,
            regions,
            overwrites,
            keys,
            called,
            whole_file,
            exclusive_files,
            revalidated_from,
            git_ignored,
        } => {
            validate_tool_identity(operation)?;
            ensure(
                called.len() <= crate::MAX_CALL_SITES
                    && called.iter().all(|name| crate::call_name(name)),
                "invalid_called",
                "An admission names at most 64 called names, each of 1 to 128 bytes without control characters",
            )?;
            ensure(
                git_ignored
                    .as_ref()
                    .is_none_or(|ignored| ignored.len() <= paths.len()),
                "invalid_git_ignored",
                "An admission's git_ignored names no more paths than it requests",
            )?;
            Ok(AdmitArgs {
                session_id,
                paths,
                ttl_ms: *ttl_ms,
                operation: Some(operation.clone()),
                base: Some(normalized_files(base)?),
                regions,
                overwrites,
                keys,
                called,
                whole_file,
                exclusive_files: *exclusive_files,
                revalidated_from,
                git_ignored: git_ignored.as_deref(),
                ..Default::default()
            })
        }
        _ => Err(error("invalid_command", "Not an admission request")),
    }
}

fn ensure_requested(
    files: &[ObservedFile],
    paths: &[String],
    code: &str,
    label: &str,
) -> Result<(), CoreError> {
    if let Some(extra) = files
        .iter()
        .find(|file| paths.binary_search(&file.path).is_err())
    {
        return Err(error(
            code,
            &format!(
                "{label} names {:?}, which this admission does not request",
                extra.path
            ),
        ));
    }
    Ok(())
}

enum BaseCheck {
    Ready {
        base_unknown: Vec<String>,
        check: crate::keys::KeyCheck,
    },
    Refused(Box<Decision>),
}

#[allow(clippy::too_many_arguments)]
fn check_admit_base(
    state: &State,
    session: &Session,
    paths: &[String],
    expected: &[ObservedFile],
    args: &AdmitArgs<'_>,
    check: crate::keys::KeyCheck,
    refused: &impl Fn(RefusalKind, Option<&String>) -> Event,
    now_ms: u64,
) -> Result<BaseCheck, CoreError> {
    let Some(base) = &args.base else {
        return Ok(BaseCheck::Ready {
            base_unknown: Vec::new(),
            check,
        });
    };
    ensure_requested(base, paths, "invalid_base", "Base version")?;
    let mut stale = stale_files(state, session, base, expected);
    stale.retain(|file| {
        !args.exclusive_files
            || args.whole_file.contains(&file.path)
            || !args
                .revalidated_from
                .iter()
                .any(|old| old.path == file.path && old.state == file.read)
    });
    stale.extend(unseen_whole_files(
        state,
        session,
        base,
        paths,
        expected,
        args.whole_file,
    ));
    stale.retain(|file| !check.paths.contains(&file.path));
    if !stale.is_empty() || !check.stale.is_empty() {
        let mut events = told_stale(state, session, &stale, check.told, now_ms);
        let peer = stale
            .iter()
            .find_map(|file| file.changed_by.as_ref())
            .or_else(|| check.stale.iter().find_map(|key| key.changed_by.as_ref()));
        events.push(refused(RefusalKind::StaleBase, peer));
        return Ok(BaseCheck::Refused(Box::new(Decision {
            events,
            outcome: Outcome::StaleBase {
                stale,
                keys: check.stale,
            },
        })));
    }
    let unread = lines::unread_lines(state, session, base, args.overwrites);
    if !unread.is_empty() {
        let told: Vec<ObservedFile> = base
            .iter()
            .filter(|file| unread.iter().any(|lines| lines.path == file.path))
            .cloned()
            .collect();
        return Ok(BaseCheck::Refused(Box::new(Decision {
            events: vec![
                Event::SourceObserved {
                    session_id: session.session_id.clone(),
                    files: told,
                    origin: SourceOrigin::Refused,
                    at_ms: now_ms,
                    generation: state.generation,
                },
                refused(
                    RefusalKind::UnreadLines,
                    unread.first().map(|lines| &lines.session_id),
                ),
            ],
            outcome: Outcome::UnreadLines { lines: unread },
        })));
    }
    let known = known_versions(state, &session.session_id);
    let mut base_unknown: Vec<String> = paths
        .iter()
        .filter(|path| {
            let supplied = base.iter().find(|file| &file.path == *path);
            !matches!(supplied.map(|file| &file.state), Some(FileState::Missing))
                && !(supplied.is_some()
                    && (known.iter().any(|version| &version.path == *path)
                        || expected.iter().any(|claim| &claim.path == *path)))
        })
        .cloned()
        .collect();
    base_unknown.retain(|path| !check.paths.contains(path));
    base_unknown.extend(check.unknown.iter().cloned());
    base_unknown.sort();
    Ok(BaseCheck::Ready {
        base_unknown,
        check,
    })
}

pub(crate) fn decide_admit(
    state: &State,
    command: &Command,
    request_id: &str,
    now_ms: u64,
    semantic: crate::SemanticAdmission<'_>,
) -> Result<Decision, CoreError> {
    let args = parse_admit(command)?;
    crate::swarm::check_replaced(state, args.session_id)?;
    let session = current_session(state, args.session_id)?;
    let paths = normalized_paths(args.paths)?;
    let expected = normalized_files(args.expected)?;
    ensure_requested(&expected, &paths, "invalid_expected", "Expected version")?;
    lines::validate_overwrites(args.overwrites, &paths)?;
    let regions = trusted_regions(args.regions, &paths, args.base.iter().flatten())?;
    let check = crate::keys::check_writes(
        state,
        &SessionId::from(args.session_id),
        &WorkspaceId::from(session.workspace_id.as_str()),
        &paths,
        args.keys,
    )?;
    ensure(
        (1..=60_000).contains(&args.ttl_ms),
        "invalid_ttl",
        "Lease TTL must be between 1 and 60000 milliseconds",
    )?;
    let expires_at_ms = now_ms.checked_add(args.ttl_ms).ok_or_else(|| {
        error(
            "invalid_deadline",
            "Lease deadline overflows the supplied clock; use a valid monotonic timestamp",
        )
    })?;
    ensure(
        !state.leases.contains_key(request_id),
        "lease_id_reused",
        "This lease ID already exists; replay the original request through storage or use a new request ID",
    )?;
    if let Some(outcome) = crate::swarm::lead_write(state, session, &paths, args.git_ignored) {
        return Ok(Decision {
            events: Vec::new(),
            outcome,
        });
    }
    let tool_call = args.operation.is_some();
    let holders = holders_of(
        state,
        &SessionId::from(args.session_id),
        &WorkspaceId::from(session.workspace_id.as_str()),
        &paths,
        (
            if args.exclusive_files { &[] } else { &regions },
            &check.renamed_to,
        ),
        tool_call,
        now_ms,
    );
    let refused = |kind, peer: Option<&String>| Event::WriteRefused {
        session_id: args.session_id.into(),
        workspace_id: session.workspace_id.clone(),
        kind,
        paths: paths.iter().take(REFUSAL_PATHS).cloned().collect(),
        peer_session_id: peer.cloned(),
        input_digest: args
            .operation
            .as_ref()
            .map(|operation| operation.input_digest.clone()),
        renamed: Vec::new(),
        at_ms: now_ms,
        generation: state.generation,
    };
    if !holders.is_empty() {
        let waits = policy::conflict_wait_ms(state, &session.workspace_id) > 0
            || (args.exclusive_files && disjoint_holders(&holders, &regions));
        return Ok(Decision {
            events: (tool_call && !waits)
                .then(|| {
                    refused(
                        RefusalKind::Conflict,
                        holders.first().map(|holder| &holder.session_id),
                    )
                })
                .into_iter()
                .collect(),
            outcome: Outcome::Conflict {
                holders,
                semantic_status: None,
            },
        });
    }
    let (base_unknown, check) = match check_admit_base(
        state, session, &paths, &expected, &args, check, &refused, now_ms,
    )? {
        BaseCheck::Ready {
            base_unknown,
            check,
        } => (base_unknown, check),
        BaseCheck::Refused(decision) => return Ok(*decision),
    };
    if let Some(held) = interface_hold(
        state,
        session,
        &paths,
        tool_call.then_some(args.called),
        now_ms,
        semantic,
    ) {
        return Ok(held);
    }
    let lease = Lease {
        lease_id: request_id.into(),
        session_id: args.session_id.into(),
        workspace_id: session.workspace_id.clone(),
        paths,
        generation: state.generation,
        expires_at_ms,
        status: LeaseStatus::Active,
        exclusive_files: args.exclusive_files,
        operation: args.operation,
        base_unknown,
        regions,
        renamed_to: check.renamed_to,
        rebased: check.rebased,
    };
    let granted = Event::LeaseGranted {
        lease: lease.clone(),
    };
    let first_seen = keys_recorded(session, false, check.first_seen);
    Ok(Decision {
        events: [Some(granted), first_seen].into_iter().flatten().collect(),
        outcome: Outcome::Admitted { lease },
    })
}

/// Whole-file paths on disk that `session` has no recorded version of.
/// A missing path, a path the session already read or wrote, and a path
/// the call does not mark are left to the ordinary rules.
fn unseen_whole_files(
    state: &State,
    session: &Session,
    base: &[ObservedFile],
    paths: &[String],
    expected: &[ObservedFile],
    whole_file: &[String],
) -> Vec<StaleFile> {
    let known = known_versions(state, &session.session_id);
    let mut seen = BTreeSet::new();
    whole_file
        .iter()
        .filter(|path| paths.binary_search(path).is_ok() && seen.insert(path.as_str()))
        .filter_map(|path| {
            let file = base.iter().find(|file| &file.path == path)?;
            let unseen = matches!(file.state, FileState::Present { .. })
                && !known.iter().any(|version| &version.path == path)
                && !expected.iter().any(|claim| &claim.path == path);
            unseen.then(|| StaleFile {
                path: path.clone(),
                read: FileState::Missing,
                current: file.state.clone(),
                changed_by: None,
            })
        })
        .collect()
}

/// What a stale-base refusal records: each stale file's version on disk and
/// each stale key's hash, as what `session` was told and so its next base.
fn told_stale(
    state: &State,
    session: &Session,
    stale: &[StaleFile],
    keys: Vec<crate::RecordedKey>,
    now_ms: u64,
) -> Vec<Event> {
    let files = (!stale.is_empty()).then(|| Event::SourceObserved {
        session_id: session.session_id.clone(),
        files: stale
            .iter()
            .map(|file| ObservedFile {
                path: file.path.clone(),
                state: file.current.clone(),
            })
            .collect(),
        origin: SourceOrigin::Refused,
        at_ms: now_ms,
        generation: state.generation,
    });
    files
        .into_iter()
        .chain(keys_recorded(session, true, keys))
        .collect()
}

/// The record of `keys` for `session`, when there are any.
fn keys_recorded(session: &Session, refused: bool, keys: Vec<crate::RecordedKey>) -> Option<Event> {
    (!keys.is_empty()).then(|| Event::KeysRecorded {
        workspace_id: session.workspace_id.clone(),
        session_id: session.session_id.clone(),
        refused,
        keys,
    })
}

pub(crate) fn decide_complete(
    state: &State,
    session_id: &String,
    lease_id: &String,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    current_session(state, session_id)?;
    validate_id(lease_id, "lease ID")?;
    let lease = state.leases.get(lease_id).ok_or_else(|| {
        error(
            "lease_not_found",
            "Lease does not exist; inspect status for the active lease ID",
        )
    })?;
    ensure(
        lease.session_id == *session_id,
        "not_holder",
        "Only the session holding this lease can complete it",
    )?;
    ensure(
        lease.generation == state.generation,
        "stale_lease",
        "The lease belongs to a previous daemon generation; request a new admission",
    )?;
    ensure(
        lease.status != LeaseStatus::Invalidated,
        crate::ErrorCode::StaleLease.as_str(),
        "The lease belongs to a previous session process; request a new admission",
    )?;
    ensure(
        lease.status != LeaseStatus::Expired
            && !(lease.status == LeaseStatus::Active && lease.expires_at_ms <= now_ms),
        "lease_expired",
        "The lease has expired; request a new admission before continuing work",
    )?;
    ensure(
        lease.status == LeaseStatus::Active,
        "lease_not_active",
        "The lease is no longer active; replay completion through storage or request a new admission",
    )?;
    Ok(Decision {
        events: vec![Event::LeaseCompleted {
            lease_id: lease_id.clone(),
        }],
        outcome: Outcome::Completed {
            lease_id: lease_id.clone(),
        },
    })
}

pub(crate) fn decide_observe_tool_batch(
    state: &State,
    session_id: &String,
    operation_ids: &Vec<String>,
    calls: &u32,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    current_session(state, session_id)?;
    validate_batch(operation_ids, *calls)?;
    Ok(Decision {
        events: vec![Event::ToolBatchObserved {
            session_id: session_id.clone(),
            operation_ids: operation_ids.clone(),
            calls: *calls,
            at_ms: now_ms,
            generation: state.generation,
        }],
        outcome: Outcome::ToolBatchObserved {
            session_id: session_id.clone(),
            calls: *calls,
            wrote: wrote_since_boundary(state, session_id),
        },
    })
}

pub(crate) fn decide_observe_source(
    state: &State,
    session_id: &String,
    files: &Vec<ObservedFile>,
    origin: &SourceOrigin,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    current_session(state, session_id)?;
    let files = normalized_files(files)?;
    ensure(
        !files.is_empty(),
        "invalid_path",
        "Name at least one observed file version",
    )?;
    let count = u32::try_from(files.len()).unwrap_or(u32::MAX);
    Ok(Decision {
        events: vec![Event::SourceObserved {
            session_id: session_id.clone(),
            files,
            origin: *origin,
            at_ms: now_ms,
            generation: state.generation,
        }],
        outcome: Outcome::SourceObserved {
            session_id: session_id.clone(),
            files: count,
        },
    })
}

pub(crate) fn decide_policy(state: &State, workspace_id: &String) -> Result<Decision, CoreError> {
    validate_known_workspace(state, workspace_id)?;
    Ok(Decision {
        events: Vec::new(),
        outcome: Outcome::Policy {
            workspace_id: workspace_id.clone(),
            rows: policy::table(state, workspace_id),
        },
    })
}

pub(crate) fn decide_holders(
    state: &State,
    session_id: &String,
    paths: &Vec<String>,
    base: &Vec<ObservedFile>,
    regions: &Vec<PathRegions>,
    now_ms: u64,
    semantic: crate::SemanticAdmission<'_>,
) -> Result<Decision, CoreError> {
    crate::swarm::check_replaced(state, session_id)?;
    let session = current_session(state, session_id)?;
    let paths = normalized_paths(paths)?;
    let base = normalized_files(base)?;
    let regions = trusted_regions(regions, &paths, base.iter())?;
    let mut holders = holders_of(
        state,
        &SessionId::from(session_id.as_str()),
        &WorkspaceId::from(session.workspace_id.as_str()),
        &paths,
        (&regions, &[]),
        true,
        now_ms,
    );
    for conflict in semantic.conflicts(state, session, &paths, now_ms) {
        if holders
            .iter()
            .all(|held| held.lease_id != conflict.lease_id)
        {
            holders.push(conflict);
        }
    }
    Ok(Decision {
        events: Vec::new(),
        outcome: Outcome::Holders { holders },
    })
}

pub(crate) fn decide_record_refusal(
    state: &State,
    session_id: &String,
    kind: &RefusalKind,
    paths: &Vec<String>,
    peer_session_id: &Option<String>,
    renamed: &[crate::HeldRename],
    now_ms: u64,
) -> Result<Decision, CoreError> {
    ensure(
        kind.reported(),
        "invalid_refusal",
        "Only a held commit, landing or rename is reported; the coordinator records the other refusals itself",
    )?;
    if *kind == RefusalKind::RenameHeld {
        crate::rename_holds::validate_held(renamed)?;
    } else {
        ensure(
            renamed.is_empty(),
            "invalid_refusal",
            "Only a rename_held refusal names renamed names; send it without them",
        )?;
    }
    let session = known_session(state, session_id)?;
    let paths = normalized_paths(paths)?;
    if let Some(peer) = peer_session_id {
        known_session(state, peer)?;
    }
    Ok(Decision {
        events: vec![Event::WriteRefused {
            session_id: session_id.clone(),
            workspace_id: session.workspace_id.clone(),
            kind: *kind,
            paths: paths.into_iter().take(REFUSAL_PATHS).collect(),
            peer_session_id: peer_session_id.clone(),
            input_digest: None,
            renamed: renamed.to_vec(),
            at_ms: now_ms,
            generation: state.generation,
        }],
        outcome: Outcome::RefusalRecorded {
            session_id: session_id.clone(),
        },
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_write_refused(
    state: &mut State,
    session_id: &String,
    workspace_id: &String,
    kind: &RefusalKind,
    paths: &Vec<String>,
    peer_session_id: &Option<String>,
    input_digest: &Option<String>,
    at_ms: &u64,
    generation: &u64,
) -> Result<(), CoreError> {
    known_session(state, session_id)?;
    validate_known_workspace(state, workspace_id)?;
    normalized_paths(paths)?;
    ensure(
        paths.len() <= REFUSAL_PATHS
            && peer_session_id
                .as_ref()
                .is_none_or(|peer| peer.len() <= 200)
            && input_digest
                .as_ref()
                .is_none_or(|digest| is_hex_digest(digest, 64)),
        "invalid_event",
        "A refusal keeps at most 8 paths, one peer session ID and a SHA-256 input digest",
    )?;
    status_line::remember(state, workspace_id, *at_ms, *generation);
    recent::remember_refusal(state, workspace_id, paths, *at_ms, *generation);
    policy::remember_refusal(state, session_id, *kind, paths, *at_ms, *generation);
    Ok(())
}

pub(crate) fn apply_lease_granted(state: &mut State, lease: &Lease) -> Result<(), CoreError> {
    validate_id(&lease.lease_id, "lease ID")?;
    if let Some(operation) = &lease.operation {
        validate_tool_identity(operation)?;
    }
    crate::swarm::check_replaced(state, &lease.session_id)?;
    let session = current_session(state, &lease.session_id)?;
    ensure(
        lease.workspace_id == session.workspace_id
            && lease.generation == state.generation
            && lease.status == LeaseStatus::Active
            && lease.expires_at_ms != 0,
        "invalid_event",
        "Granted lease must be active in its session's current workspace and generation with a positive deadline",
    )?;
    validate_canonical_paths(&lease.paths)?;
    ensure(
        normalized_regions(&lease.regions, &lease.paths)? == lease.regions,
        "invalid_event",
        "Granted lease regions must be in their normalized order",
    )?;
    ensure(
        !state.leases.contains_key(&lease.lease_id),
        "invalid_event",
        "A lease-granted event cannot reuse an existing lease ID",
    )?;
    state.leases.insert(lease.lease_id.clone(), lease.clone());
    Ok(())
}

pub(crate) fn apply_tool_batch_observed(
    state: &mut State,
    session_id: &String,
    operation_ids: &Vec<String>,
    calls: &u32,
    generation: &u64,
) -> Result<(), CoreError> {
    current_session(state, session_id)?;
    validate_batch(operation_ids, *calls)?;
    ensure(
        *generation == state.generation,
        "invalid_event",
        "A tool batch record must belong to the current daemon generation",
    )?;
    if let Some(activity) = state.activity.get_mut(session_id) {
        activity.wrote_since_boundary = false;
    }
    Ok(())
}

pub(crate) fn apply_source_observed(
    state: &mut State,
    session_id: &String,
    files: &Vec<ObservedFile>,
    origin: &SourceOrigin,
    at_ms: &u64,
    generation: &u64,
) -> Result<(), CoreError> {
    current_session(state, session_id)?;
    ensure(
        *generation == state.generation && !files.is_empty() && normalized_files(files)? == *files,
        "invalid_event",
        "A source observation names sorted, unique files in the current generation",
    )?;
    let show_presence = *origin == SourceOrigin::Read && presence_setting(state, session_id).shown;
    if *origin == SourceOrigin::Write {
        state.record_written_versions(session_id, files, *at_ms);
    }
    let activity = activity_mut(state, session_id);
    for file in files.iter().rev() {
        activity.known.retain(|version| version.path != file.path);
        activity.known.insert(
            0,
            KnownVersion {
                path: file.path.clone(),
                state: file.state.clone(),
                at_ms: *at_ms,
            },
        );
    }
    activity.known.truncate(MAX_KNOWN);
    if show_presence {
        let paths: Vec<String> = files.iter().map(|file| file.path.clone()).collect();
        look(activity, PresenceKind::Read, &paths, *at_ms);
    }
    Ok(())
}

pub(crate) fn apply_lease_ended(
    state: &mut State,
    event: &Event,
    lease_id: &String,
) -> Result<(), CoreError> {
    validate_id(lease_id, "lease ID")?;
    let lease = state
        .leases
        .get_mut(lease_id)
        .ok_or_else(|| error("invalid_event", "Lease event references an unknown lease"))?;
    ensure(
        lease.status == LeaseStatus::Active && lease.generation == state.generation,
        "invalid_event",
        "Only an active lease in the current generation can end",
    )?;
    lease.status = if matches!(event, Event::LeaseCompleted { .. }) {
        LeaseStatus::Completed
    } else {
        LeaseStatus::Expired
    };
    Ok(())
}
