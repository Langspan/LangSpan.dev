//! `langspan review`: read-only local review delta, tree-bound check evidence,
//! short reviewer handoffs, and carried-forward unresolved concerns (issue #1072).

mod git_delta;
mod render;
mod store;

use crate::cli::options::no_unused_options;
use crate::client;
use crate::git;
use crate::integrate;
use crate::protocol::Request;
use crate::store::wall_now_ms;
use crate::text::clean;
use crate::text::redact::redact;
use git_delta::{RevisionPoint, compare, resolve_commit, short_oid, validate_rev};
use langspan_core::{CheckRecord, CheckResult, Command, Event, Outcome, Recipient, State};
use render::{
    ChecksSource, ConcernResolved, HandoffRecorded, ReviewCheck, ReviewView, WorkspaceHandoff,
    render_concern_resolved, render_handoff_recorded, render_view,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use store::{Disposition, HandoffInput, ResolveInput, load, record_handoff, resolve_concern};

const GIT_DEADLINE: Duration = Duration::from_secs(30);
const MAX_WORKSPACE_HANDOFFS: usize = 8;
const MAX_EVENT_PAGES: usize = 20;
const EVENT_PAGE_LIMIT: u32 = 1000;

/// Reads historical `CheckRecorded` events from the coordinator so a failed
/// run that a later rerun of the same check name replaced in `State::checks`
/// still appears in the review comparison.
fn event_log_checks(
    state_dir: &Path,
    workspaces: &BTreeSet<&str>,
    missing: &mut Vec<String>,
) -> Vec<CheckRecord> {
    let mut records = Vec::new();
    if workspaces.is_empty() {
        return records;
    }
    let bounds = crate::store::EventReader::open(&state_dir.join("state.sqlite3"))
        .and_then(|reader| reader.kept());
    let (first, head) = match bounds {
        Ok(bounds) => bounds,
        Err(error) => {
            missing.push(format!("Historical check coverage is unavailable: {error}"));
            return records;
        }
    };
    let mut after = head.saturating_sub(u64::from(EVENT_PAGE_LIMIT) * MAX_EVENT_PAGES as u64);
    if first > 1 || after >= first && first > 0 {
        missing.push(format!(
            "Earlier check history is outside this review. Coverage starts at event {}.",
            first.max(after + 1)
        ));
    }
    for _ in 0..MAX_EVENT_PAGES {
        if after >= head {
            break;
        }
        let request = Request::new(
            "read",
            Command::Events {
                after,
                limit: EVENT_PAGE_LIMIT,
            },
        );
        let Ok(response) = client::call(state_dir, &request) else {
            break;
        };
        let Outcome::Events { events } = response.outcome else {
            break;
        };
        if events.is_empty() {
            break;
        }
        for recorded in events {
            after = recorded.seq;
            if after <= head
                && let Event::CheckRecorded { check, .. } = recorded.event
                && workspaces.contains(check.workspace_id.as_str())
            {
                records.push(check);
            }
        }
    }
    if after < head {
        missing.push(format!(
            "Historical check coverage is incomplete after event {after} of {head}."
        ));
    }
    records
}

/// Entry point for `langspan review`, `langspan review handoff`, and
/// `langspan review resolve`.
pub fn run(
    state_dir: &Path,
    words: &[&str],
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, crate::Error> {
    match words {
        [] => compare_view(state_dir, options, json),
        ["handoff"] => record_handoff_cmd(state_dir, options, json),
        ["resolve", concern_id] => resolve_concern_cmd(state_dir, concern_id, options, json),
        _ => Err(
            "usage: langspan review [--since REV] [--to REV] [--root DIR] [--workspace ID] | review handoff --summary TEXT [--checking-for TEXT] [--unverified TEXT] [--concern TEXT]... [--rev REV] [--root DIR] | review resolve CONCERN_ID --disposition addressed|accepted|dismissed (--evidence TEXT | --note TEXT) [--root DIR]"
                .into(),
        ),
    }
}

fn root_dir(options: &mut BTreeMap<String, String>) -> Result<PathBuf, crate::Error> {
    match options.remove("--root") {
        Some(root) => Ok(PathBuf::from(root)),
        None => Ok(std::env::current_dir()?),
    }
}

fn print_output<T: serde::Serialize>(
    value: &T,
    json: bool,
    render: impl FnOnce(&T) -> String,
) -> Result<(), crate::Error> {
    if json {
        println!("{}", serde_json::to_string(value)?);
    } else {
        print!("{}", render(value));
    }
    Ok(())
}

fn matching_workspaces(
    state: &State,
    repo: &git::Identity,
    requested: Option<&str>,
    deadline: Instant,
    missing: &mut Vec<String>,
) -> Vec<String> {
    if let Some(id) = requested {
        if state.workspaces().contains_key(id) {
            return vec![id.to_owned()];
        }
        missing.push(format!(
            "workspace {id:?} is not registered in the coordinator; no check records available"
        ));
        return Vec::new();
    }
    let mut matched = Vec::new();
    for (id, workspace) in state.workspaces() {
        let ws_path = Path::new(&workspace.root);
        let same_root = std::fs::canonicalize(ws_path).is_ok_and(|canon| canon == repo.root);
        let same_repo = same_root
            || git::identity(ws_path, deadline)
                .is_ok_and(|other| other.common_dir == repo.common_dir);
        if same_repo {
            matched.push(id.to_string());
        }
    }
    if matched.is_empty() {
        missing.push(
            "no registered workspace matches this repository; no check records available".into(),
        );
    }
    matched
}

fn collect_checks_and_handoffs(
    state_dir: &Path,
    repo: &git::Identity,
    requested_workspace: Option<&str>,
    revisions: &[RevisionPoint],
    candidate_tree: Option<&str>,
    deadline: Instant,
    missing: &mut Vec<String>,
) -> (ChecksSource, Vec<ReviewCheck>, Vec<WorkspaceHandoff>) {
    let (state, _) = match client::status_from(state_dir, &["workspaces", "checks", "messages"]) {
        Ok(pair) => pair,
        Err(error) => {
            let detail = error.to_string();
            missing.push(format!(
                "coordinator unavailable; check records could not be read ({detail})"
            ));
            return (ChecksSource::Unavailable { detail }, Vec::new(), Vec::new());
        }
    };

    let workspaces = matching_workspaces(&state, repo, requested_workspace, deadline, missing);
    let mut labels_by_tree: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for rev in revisions {
        let entry = labels_by_tree.entry(rev.tree_oid.as_str()).or_default();
        if !entry.contains(&rev.label) {
            entry.push(rev.label.clone());
        }
    }

    let mut checks = Vec::new();
    let mut seen_check_ids = BTreeSet::new();
    let mut workspace_handoffs = Vec::new();
    let workspace_set: BTreeSet<&str> = workspaces.iter().map(String::as_str).collect();
    let mut push_check = |record: &CheckRecord| {
        let Some(matched_revisions) = labels_by_tree.get(record.tree_oid.as_str()) else {
            return;
        };
        if !seen_check_ids.insert(record.check_id.clone()) {
            return;
        }
        let (outcome, exit_code) = match record.result {
            CheckResult::Passed {} => ("passed", None),
            CheckResult::Failed { exit_code } => ("failed", Some(exit_code)),
            CheckResult::Inconclusive {} => ("inconclusive", None),
        };
        let applies_to_candidate = candidate_tree.is_some_and(|tree| tree == record.tree_oid);
        checks.push(ReviewCheck {
            check_id: record.check_id.clone(),
            workspace_id: record.workspace_id.clone(),
            name: clean(&redact(&record.name), 128),
            command: clean(&redact(&record.command), 512),
            outcome,
            exit_code,
            tree_oid: record.tree_oid.clone(),
            head_oid: record.head_oid.clone(),
            duration_ms: record.duration_ms,
            recorded_ms: record.recorded_ms,
            changed_since: record.changed_since,
            applies_to_candidate,
            matched_revisions: matched_revisions.clone(),
        });
    };

    for ws_id in &workspaces {
        if let Some(records) = state.checks().get(ws_id) {
            for record in records {
                push_check(record);
            }
        }
        if let Some(messages) = state.messages().get(ws_id) {
            for message in messages {
                if !message.retracted && matches!(message.to, Recipient::NextSession { .. }) {
                    workspace_handoffs.push(WorkspaceHandoff {
                        workspace_id: ws_id.clone(),
                        message_id: message.message_id.clone(),
                        from: message.from.clone(),
                        text: clean(&redact(&message.text), 300),
                        paths: message
                            .paths
                            .iter()
                            .map(|path| clean(&redact(path), 256))
                            .collect(),
                    });
                }
            }
        }
    }
    for record in &event_log_checks(state_dir, &workspace_set, missing) {
        push_check(record);
    }

    checks.sort_by(|a, b| {
        a.recorded_ms
            .cmp(&b.recorded_ms)
            .then_with(|| a.check_id.cmp(&b.check_id))
    });
    if workspace_handoffs.len() > MAX_WORKSPACE_HANDOFFS {
        let drop_count = workspace_handoffs.len() - MAX_WORKSPACE_HANDOFFS;
        workspace_handoffs.drain(..drop_count);
    }

    if let Some(cand_tree) = candidate_tree
        && !workspaces.is_empty()
        && !checks.iter().any(|check| check.applies_to_candidate)
    {
        missing.push(format!("no check found for candidate tree {cand_tree}"));
    }

    (
        ChecksSource::Coordinator { workspaces },
        checks,
        workspace_handoffs,
    )
}

fn compare_view(
    state_dir: &Path,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, crate::Error> {
    let since = options.remove("--since");
    let to = options.remove("--to");
    let workspace = options.remove("--workspace");
    let root = root_dir(options)?;
    no_unused_options(options)?;

    let deadline = Instant::now() + GIT_DEADLINE;
    let repo = git::identity(&root, deadline).map_err(|error| {
        format!(
            "cannot inspect repository at {}: {error}; run inside a Git checkout or pass --root DIR",
            root.display()
        )
    })?;
    let stored = load(state_dir, &repo.common_dir)?;
    let handoff = stored.as_ref().and_then(|s| s.latest_handoff.clone());
    let mut comparison = compare(
        &repo.root,
        since.as_deref(),
        to.as_deref(),
        handoff.as_ref(),
        deadline,
    )?;

    let (checks_source, checks, workspace_handoffs) = collect_checks_and_handoffs(
        state_dir,
        &repo,
        workspace.as_deref(),
        &comparison.revisions,
        comparison.candidate.tree_oid(),
        deadline,
        &mut comparison.missing_evidence,
    );

    let (unresolved_concerns, resolved_concerns) = match stored {
        Some(store) => store
            .concerns
            .into_iter()
            .partition(|concern| concern.resolution.is_none()),
        None => (Vec::new(), Vec::new()),
    };

    let view = ReviewView {
        repository_root: repo.root.to_string_lossy().into_owned(),
        base: comparison.base,
        candidate: comparison.candidate,
        identity: comparison.identity,
        deltas: comparison.deltas,
        steps_truncated: comparison.steps_truncated,
        checks_source,
        checks,
        missing_evidence: comparison.missing_evidence,
        handoff,
        workspace_handoffs,
        unresolved_concerns,
        resolved_concerns,
    };
    print_output(&view, json, render_view)?;
    Ok(0)
}

fn record_handoff_cmd(
    state_dir: &Path,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, crate::Error> {
    let summary = options.remove("--summary");
    let checking_for = options.remove("--checking-for");
    let unverified = options.remove("--unverified");
    let concerns_raw = options.remove("--concern");
    let rev = options.remove("--rev");
    let producer = if options.remove("--submit").is_some() {
        Some(
            options
                .remove("--session")
                .ok_or("give the reviewed commit's producer with --session ID")?,
        )
    } else {
        None
    };
    let root = root_dir(options)?;
    no_unused_options(options)?;

    let summary = summary.ok_or("--summary TEXT is required for `langspan review handoff`")?;
    let concerns: Vec<String> = match concerns_raw {
        Some(joined) => joined.split('\n').map(str::to_owned).collect(),
        None => Vec::new(),
    };

    let deadline = Instant::now() + GIT_DEADLINE;
    let repo = git::identity(&root, deadline).map_err(|error| {
        format!(
            "cannot inspect repository at {}: {error}; run inside a Git checkout or pass --root DIR",
            root.display()
        )
    })?;

    let (commit_oid, tree_oid, rev_label) = match rev.as_deref() {
        Some(rev_name) => {
            let rev_name = validate_rev(rev_name)?;
            let commit = resolve_commit(&repo.root, rev_name, deadline)?.ok_or_else(|| {
                format!("revision {rev_name:?} does not resolve to a commit in this repository")
            })?;
            (
                Some(commit.commit_oid),
                commit.tree_oid,
                rev_name.to_owned(),
            )
        }
        None => {
            let (head_oid, working_tree_oid) =
                integrate::working_tree(&repo.root, deadline).map_err(crate::Error::from)?;
            let label = match &head_oid {
                Some(oid) => match resolve_commit(&repo.root, oid, deadline)? {
                    Some(commit) if commit.tree_oid == working_tree_oid => {
                        format!("HEAD ({})", short_oid(oid))
                    }
                    _ => format!("working tree on {}", short_oid(oid)),
                },
                None => "working tree (unborn HEAD)".into(),
            };
            (head_oid, working_tree_oid, label)
        }
    };

    if producer.is_some() && (rev.is_none() || rev != commit_oid) {
        return Err("to submit this review, pass the accepted full commit ID with --rev".into());
    }
    let (handoff, added_concerns, unresolved_concerns) = record_handoff(
        state_dir,
        &repo.common_dir,
        HandoffInput {
            commit_oid,
            tree_oid,
            rev_label,
            summary,
            checking_for,
            unverified,
            concerns,
            recorded_ms: wall_now_ms(),
        },
    )?;

    let receipt = match (producer, &handoff.commit_oid) {
        (Some(session), Some(oid)) => Some(crate::landing::gate::submit(
            state_dir,
            &repo.root,
            &session,
            std::slice::from_ref(oid),
        )?),
        _ => None,
    };
    let result = HandoffRecorded {
        receipt,
        handoff,
        added_concerns,
        unresolved_concerns,
    };
    print_output(&result, json, render_handoff_recorded)?;
    Ok(0)
}

fn resolve_concern_cmd(
    state_dir: &Path,
    concern_id: &str,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, crate::Error> {
    let disposition_raw = options.remove("--disposition");
    let evidence = options.remove("--evidence");
    let note = options.remove("--note");
    let root = root_dir(options)?;
    no_unused_options(options)?;

    let disposition_raw = disposition_raw.ok_or(
        "--disposition addressed|accepted|dismissed is required for `langspan review resolve`",
    )?;
    let disposition = Disposition::parse(&disposition_raw)?;
    if evidence.is_none() && note.is_none() {
        return Err(
            "resolving a concern requires --evidence TEXT or --note TEXT explaining what verified or settled it"
                .into(),
        );
    }

    let deadline = Instant::now() + GIT_DEADLINE;
    let repo = git::identity(&root, deadline).map_err(|error| {
        format!(
            "cannot inspect repository at {}: {error}; run inside a Git checkout or pass --root DIR",
            root.display()
        )
    })?;
    let (resolved_commit_oid, resolved_tree_oid) =
        match integrate::working_tree(&repo.root, deadline) {
            Ok((head, tree)) => (head, Some(tree)),
            Err(_) => (None, None),
        };

    let concern = resolve_concern(
        state_dir,
        &repo.common_dir,
        ResolveInput {
            concern_id: concern_id.to_owned(),
            disposition,
            evidence,
            note,
            resolved_ms: wall_now_ms(),
            resolved_commit_oid,
            resolved_tree_oid,
        },
    )?;
    let result = ConcernResolved { concern };
    print_output(&result, json, render_concern_resolved)?;
    Ok(0)
}

#[cfg(test)]
mod review_tests {
    use super::git_delta::{IdentityRelation, classify_identity, parse_diff_tree_z, validate_rev};
    use super::store::{
        Disposition, HandoffInput, ResolveInput, load, record_handoff, resolve_concern,
    };
    use std::collections::BTreeSet;
    use std::path::PathBuf;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("ls-review-unit-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        dir
    }

    #[test]
    fn review_validate_rev_accepts_revisions_and_rejects_options_or_ranges() {
        for ok in [
            "HEAD",
            "HEAD~1",
            "HEAD^2",
            "main",
            "feature/fix-1066",
            "743058cf",
        ] {
            assert_eq!(validate_rev(ok).unwrap(), ok);
        }
        for bad in [
            "",
            "-n",
            "--all",
            "main..HEAD",
            "HEAD@{1}",
            "HEAD:file.rs",
            "with space",
            "line\nbreak",
        ] {
            assert!(validate_rev(bad).is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn review_parse_diff_tree_handles_modifies_renames_and_untracked() {
        let raw = b"M\0src/lib.rs\0A\0docs/notes.md\0R100\0old.rs\0new.rs\0D\0gone.rs\0";
        let mut untracked = BTreeSet::new();
        untracked.insert(b"docs/notes.md".to_vec());
        let (files, total, truncated) = parse_diff_tree_z(raw, &untracked);
        assert_eq!(total, 4);
        assert!(!truncated);
        assert_eq!(files.len(), 4);
        assert_eq!(files[0].status, "M");
        assert_eq!(files[0].path, "src/lib.rs");
        assert!(!files[0].untracked);
        assert_eq!(files[1].status, "A");
        assert_eq!(files[1].path, "docs/notes.md");
        assert!(files[1].untracked);
        assert_eq!(files[2].status, "R");
        assert_eq!(files[2].old_path.as_deref(), Some("old.rs"));
        assert_eq!(files[2].path, "new.rs");
        assert_eq!(files[3].status, "D");
        assert_eq!(files[3].path, "gone.rs");
    }

    #[test]
    fn review_classify_identity_distinguishes_commit_vs_tree() {
        let same_tree = classify_identity(
            Some("aaaa"),
            Some("1111"),
            Some("bbbb"),
            Some("1111"),
            false,
            Some(false),
            0,
        );
        assert_eq!(
            same_tree.relation,
            IdentityRelation::CommitRewrittenSameTree
        );
        assert_eq!(same_tree.commit_changed, Some(true));
        assert_eq!(same_tree.tree_changed, Some(false));
        assert!(same_tree.summary.contains("same content identity"));

        let dirty = classify_identity(
            Some("aaaa"),
            Some("1111"),
            Some("aaaa"),
            Some("2222"),
            true,
            Some(true),
            0,
        );
        assert_eq!(dirty.relation, IdentityRelation::UncommittedChanges);
        assert_eq!(dirty.commit_changed, Some(false));
        assert_eq!(dirty.tree_changed, Some(true));

        let advanced = classify_identity(
            Some("aaaa"),
            Some("1111"),
            Some("cccc"),
            Some("3333"),
            false,
            Some(true),
            2,
        );
        assert_eq!(advanced.relation, IdentityRelation::Advanced);
        assert_eq!(advanced.commit_changed, Some(true));
        assert_eq!(advanced.tree_changed, Some(true));
    }

    #[test]
    fn review_store_carries_forward_concerns_and_requires_explicit_resolution() {
        let dir = temp_dir("store");
        let state_dir = dir.join("state");
        std::fs::create_dir(&state_dir).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&state_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let repo_common = dir.join("repo/.git");

        let (h1, added1, open1) = record_handoff(
            &state_dir,
            &repo_common,
            HandoffInput {
                commit_oid: Some("1111".into()),
                tree_oid: "aaaa".into(),
                rev_label: "base".into(),
                summary: "checked batch assertions".into(),
                checking_for: Some("false green when 4 assertions were weakened".into()),
                unverified: Some("hosted CI on newer docs head".into()),
                concerns: vec!["confirm all 4 assertions test real failure path".into()],
                recorded_ms: 1000,
            },
        )
        .unwrap();
        assert_eq!(h1.tree_oid, "aaaa");
        assert_eq!(added1.len(), 1);
        assert_eq!(added1[0].id, "C1");
        assert_eq!(open1, 1);

        // Recording a second handoff keeps C1 unresolved and appends C2.
        let (_, added2, open2) = record_handoff(
            &state_dir,
            &repo_common,
            HandoffInput {
                commit_oid: Some("2222".into()),
                tree_oid: "bbbb".into(),
                rev_label: "fix".into(),
                summary: "second pass".into(),
                checking_for: None,
                unverified: None,
                concerns: vec!["verify error path".into()],
                recorded_ms: 2000,
            },
        )
        .unwrap();
        assert_eq!(added2[0].id, "C2");
        assert_eq!(open2, 2);

        // Resolution without evidence or note is refused.
        let missing_ev = resolve_concern(
            &state_dir,
            &repo_common,
            ResolveInput {
                concern_id: "C1".into(),
                disposition: Disposition::Addressed,
                evidence: None,
                note: None,
                resolved_ms: 3000,
                resolved_commit_oid: Some("2222".into()),
                resolved_tree_oid: Some("bbbb".into()),
            },
        );
        assert!(missing_ev.is_err());

        // Resolution with explicit disposition and evidence succeeds.
        let resolved = resolve_concern(
            &state_dir,
            &repo_common,
            ResolveInput {
                concern_id: "C1".into(),
                disposition: Disposition::Addressed,
                evidence: Some("ran cargo test --test batch and inspected all 4 assertions".into()),
                note: None,
                resolved_ms: 3000,
                resolved_commit_oid: Some("2222".into()),
                resolved_tree_oid: Some("bbbb".into()),
            },
        )
        .unwrap();
        assert_eq!(resolved.id, "C1");
        assert_eq!(
            resolved.resolution.as_ref().unwrap().disposition,
            Disposition::Addressed
        );

        // Double resolution is refused.
        let twice = resolve_concern(
            &state_dir,
            &repo_common,
            ResolveInput {
                concern_id: "C1".into(),
                disposition: Disposition::Dismissed,
                evidence: None,
                note: Some("duplicate".into()),
                resolved_ms: 4000,
                resolved_commit_oid: None,
                resolved_tree_oid: None,
            },
        );
        assert!(twice.is_err());

        // C2 remains unresolved; store file is owner-only 0600 on Unix.
        let loaded = load(&state_dir, &repo_common).unwrap().unwrap();
        assert_eq!(loaded.concerns.len(), 2);
        assert!(loaded.concerns[0].resolution.is_some());
        assert!(loaded.concerns[1].resolution.is_none());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let entries: Vec<_> = std::fs::read_dir(state_dir.join("review"))
                .unwrap()
                .map(|e| e.unwrap().path())
                .collect();
            assert_eq!(entries.len(), 2);
            for entry in &entries {
                let mode = std::fs::metadata(entry).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o600, "expected 0600 on {}", entry.display());
            }
            let json_path = entries
                .iter()
                .find(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
                .expect("review store json file");
            assert!(
                entries
                    .iter()
                    .any(|p| p.extension().and_then(|e| e.to_str()) == Some("lock")),
                "expected per-repo lock file alongside store"
            );
            // Corrupt store fails fast instead of silently resetting.
            std::fs::write(json_path, b"{not valid json").unwrap();
            assert!(load(&state_dir, &repo_common).is_err());
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
