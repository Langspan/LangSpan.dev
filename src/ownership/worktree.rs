pub(crate) use super::baseline;
pub(crate) use super::commit::{Guarded, guard_hook as guard_commit};
pub(crate) mod push_hook {
    pub(crate) use crate::ownership::git_hook::{
        ENTRY, PushFile, complete, is_only_ours, lines_to_add, push_file, runs_the_entry,
    };
}
pub(crate) use super::head_files::{read as read_blobs, unchanged as unchanged_since};
pub(crate) use super::left_by_0_71::refusal as refusal_in_an_old_folder;
pub(crate) use super::line_authors::before_stop;
pub(crate) use super::own_folder::{
    MOVES, Own, Touch, after_a_commit, announced, anothers, end_turns, folder_for, line_back, news,
    own_folder_in, prepare, settle as settle_folder, takes_over, touched, unfinished, wake,
};
pub(crate) use super::shell_credit::{Candidate, record_shell, reformat_authors};
use super::{liveness::live_in, uncommitted};
pub(crate) use crate::ownership::formatter::notice as formatter_notice;
pub(crate) use crate::ownership::journal::{
    Origin, before_edit, before_shell, head_state, read_file, record_partial, record_with_edits,
    rewrites_others,
};
use crate::{
    fs::file_state::{file_content, version_of},
    hosts::port::Config,
    ids::is_own,
    shell::Snapshot,
};
use langspan_core::{MAX_LEFT, MAX_WRITTEN, WrittenLines};
use std::{collections::BTreeSet, path::Path, time::Instant};

#[cfg(test)]
pub(crate) use crate::ownership::journal::write_for_test;

pub(crate) fn session_paths(
    state_dir: &Path,
    root: &Path,
    me: &str,
    deadline: Instant,
) -> Vec<String> {
    crate::ownership::journal::entries_until(state_dir, root, deadline)
        .0
        .into_iter()
        .filter(|entry| is_own(me, &entry.session_id))
        .map(|entry| entry.path)
        .collect()
}

const LEFT_PATHS: usize = 32;

pub(crate) fn left_sessions(
    state_dir: &Path,
    root: &Path,
    me: &str,
    deadline: Instant,
) -> Vec<String> {
    uncommitted::sessions_with_changes(state_dir, root, me, deadline, MAX_LEFT, LEFT_PATHS)
}

fn replaced_lines(
    config: &Config,
    session_id: &str,
    before: &Snapshot,
    paths: &[String],
    deadline: Instant,
) -> Result<Vec<WrittenLines>, crate::Error> {
    let entries = crate::ownership::journal::entries_for(&config.state_dir, &config.root, paths);
    let now_ms = crate::shell::now_ms();
    let mut found = Vec::new();
    for path in paths {
        if Instant::now() >= deadline {
            break;
        }
        if !entries
            .iter()
            .any(|entry| &entry.path == path && !is_own(session_id, &entry.session_id))
        {
            continue;
        }
        let Some(base) = crate::ownership::journal::shell_before(
            &config.state_dir,
            &config.root,
            before,
            path,
            deadline,
        ) else {
            continue;
        };
        let Some(now) = crate::ownership::journal::read_file(&config.root, path) else {
            continue;
        };
        let now = now.unwrap_or_default();
        let (Ok(old), Ok(new)) = (std::str::from_utf8(&base), std::str::from_utf8(&now)) else {
            continue;
        };
        let Some(changes) = crate::regions::line_diff::compared(old, new) else {
            continue;
        };
        let ranges = crate::ownership::lines::changed_ranges(&changes);
        found.extend(
            crate::ownership::overwritten(&entries, session_id, path, &base, Some(&ranges), now_ms)
                .into_iter()
                .filter(|written| !is_own(session_id, &written.session_id)),
        );
    }
    if found.is_empty() {
        return Ok(found);
    }
    let writers = found.iter().map(|written| written.session_id.as_str());
    let live = live_in(&config.state_dir, &config.workspace_id, writers, deadline)?;
    found.retain(|written| live.has(&written.session_id));
    found.sort_by_key(|written| written.age_ms);
    found.truncate(MAX_WRITTEN);
    Ok(found)
}

pub(crate) fn replaced_in(
    config: &Config,
    session_id: &str,
    before: &Snapshot,
    changed: &[String],
    skipped: [&[String]; 2],
    deadline: Instant,
) -> Result<Vec<WrittenLines>, crate::Error> {
    let paths: Vec<String> = changed
        .iter()
        .filter(|path| !skipped.iter().any(|skip| skip.contains(path)))
        .cloned()
        .collect();
    replaced_lines(config, session_id, before, &paths, deadline)
}

pub(crate) fn fitted(
    config: &Config,
    mut found: Vec<WrittenLines>,
    deadline: Instant,
) -> (Vec<WrittenLines>, Option<String>) {
    if found.len() <= MAX_WRITTEN {
        return (found, None);
    }
    let writers = found.iter().map(|written| written.session_id.as_str());
    let live = live_in(&config.state_dir, &config.workspace_id, writers, deadline);
    if let Ok(live) = &live {
        found.retain(|w| live.nearest(&w.session_id) == Some(w.session_id.as_str()));
    }
    let mut files = BTreeSet::new();
    let (mut kept, rest): (Vec<_>, Vec<_>) =
        (found.into_iter()).partition(|written| files.insert(written.path.clone()));
    kept.extend(rest);
    kept.truncate(MAX_WRITTEN);
    (kept, live.err().map(|why| why.to_string()))
}

pub(crate) type Located = (
    Vec<langspan_core::ObservedFile>,
    Vec<langspan_core::PathRegions>,
    Vec<langspan_core::WrittenLines>,
    std::collections::BTreeMap<String, String>,
    Option<String>,
);

pub(crate) fn located_files(
    root: &Path,
    keys: &[String],
    edits: &[(String, crate::regions::Edit)],
    locate_until: Instant,
    journal: Option<(&Path, &str)>,
) -> Located {
    let journal = journal.filter(|_| Instant::now() < locate_until);
    let journal = journal.map(|(state_dir, session_id)| {
        (
            crate::ownership::journal::entries_for(state_dir, root, keys),
            session_id,
        )
    });
    let mut base = Vec::new();
    let mut regions = Vec::new();
    let mut placed = 0;
    let mut originals = std::collections::BTreeMap::new();
    let mut overwrites: Vec<langspan_core::WrittenLines> = Vec::new();
    let now_ms = crate::shell::now_ms();
    for key in keys {
        let Some(content) = file_content(root, key) else {
            continue;
        };
        base.push(langspan_core::ObservedFile {
            path: key.clone(),
            state: version_of(content.as_deref()),
        });
        let in_time = Instant::now() < locate_until;
        let edit = edits
            .iter()
            .find(|(path, _)| path == key)
            .map(|(_, edit)| edit)
            .filter(|_| in_time);
        if let (Some(bytes), Some(edit)) = (&content, edit)
            && let Some(located) = crate::regions::locate(key, bytes, edit)
            && placed + located.regions.len() <= langspan_core::MAX_REGIONS
        {
            placed += located.regions.len();
            regions.push(located);
        }
        if let (Some(bytes), Some((entries, session_id)), true) = (&content, &journal, in_time) {
            let changed = edit
                .and_then(|edit| crate::ownership::lines::changes(Some(bytes), edit))
                .map(|changes| crate::ownership::lines::changed_ranges(&changes));
            overwrites.extend(crate::ownership::overwritten(
                entries,
                session_id,
                key,
                bytes,
                changed.as_deref(),
                now_ms,
            ));
        }
        if matches!(
            edit,
            Some(crate::regions::Edit::Replace(_) | crate::regions::Edit::Hunks(_))
        ) && let Some(bytes) = content
            && bytes.len() <= crate::regions::MAX_LOCATED_BYTES
            && let Ok(text) = String::from_utf8(bytes)
        {
            originals.insert(key.clone(), text);
        }
    }
    (base, regions, overwrites, originals, None)
}

#[cfg(test)]
mod journal_lookup {
    use super::*;
    use std::{fs, time::Duration};

    #[test]
    fn a_writes_admission_reads_no_journal_entry_of_another_path() {
        let base = std::env::temp_dir().join(format!("ls-hook-journal-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (state, root) = (base.join("state"), base.join("root"));
        fs::create_dir_all(&root).unwrap();
        crate::fs::local::private_directory(&state).unwrap();
        let others: Vec<String> = (0..20).map(|i| format!("m{i}.rs")).collect();
        for path in &others {
            fs::write(root.join(path), "x\n").unwrap();
        }
        for op in 0..10 {
            crate::ownership::journal::record(
                &state,
                &root,
                "peer",
                &others,
                crate::ownership::journal::Origin::Edit {
                    operation_id: &format!("op-{op}"),
                },
            )
            .unwrap();
        }
        assert_eq!(crate::ownership::journal::entries(&state, &root).len(), 200);
        crate::ownership::journal::entry_reads();
        fs::write(root.join("fresh.rs"), "y\n").unwrap();
        let keys = ["fresh.rs".to_owned()];
        let (base_files, _, overwrites, ..) =
            located_files(&root, &keys, &[], Instant::now(), Some((&state, "me")));
        assert_eq!(base_files.len(), 1);
        assert!(overwrites.is_empty());
        assert_eq!(crate::ownership::journal::entry_reads(), 0);
        let later = Instant::now() + Duration::from_secs(60);
        located_files(&root, &others[..1], &[], later, Some((&state, "me")));
        assert_eq!(crate::ownership::journal::entry_reads(), 10);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_cut_leaves_each_file_its_newest_writer() {
        let config = Config {
            workspace_id: "w".into(),
            root: "/nonexistent".into(),
            ..Config::new(
                "/nonexistent".into(),
                crate::hosts::vendor::Vendor::ClaudeCode,
            )
        };
        let written = |path: &str, age_ms: u64| WrittenLines {
            path: path.into(),
            session_id: format!("claude-code.s{age_ms}"),
            lines: Vec::new(),
            age_ms,
        };
        let mut found: Vec<_> = (0..70).map(|age| written("a", age)).collect();
        found.push(written("b", 99));
        let later = Instant::now() + Duration::from_secs(1);
        let (all, unsure) = fitted(&config, found[..64].to_vec(), later);
        assert_eq!((all.as_slice(), unsure), (&found[..64], None));
        let (kept, unsure) = fitted(&config, found.clone(), later);
        assert!(unsure.unwrap().starts_with("coordinator: "));
        assert_eq!(kept.len(), MAX_WRITTEN);
        assert_eq!(kept[..2], [found[0].clone(), found[70].clone()]);
        assert_eq!(kept[2..], found[1..63]);
    }

    #[test]
    fn past_the_locating_deadline_no_written_lines_are_sent() {
        let base = std::env::temp_dir().join(format!("ls-hook-late-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (state, root) = (base.join("state"), base.join("root"));
        fs::create_dir_all(&root).unwrap();
        crate::fs::local::private_directory(&state).unwrap();
        let keys = ["a.txt".to_owned()];
        fs::write(root.join("a.txt"), "old line\n").unwrap();
        crate::ownership::journal::before_edit(&state, "op-1", "peer", &root, &keys).unwrap();
        fs::write(root.join("a.txt"), "peer's fresh line\n").unwrap();
        crate::ownership::journal::record(
            &state,
            &root,
            "peer",
            &keys,
            crate::ownership::journal::Origin::Edit {
                operation_id: "op-1",
            },
        )
        .unwrap();
        let later = Instant::now() + Duration::from_secs(60);
        let (_, _, overwrites, ..) = located_files(&root, &keys, &[], later, Some((&state, "me")));
        assert_eq!(overwrites.len(), 1, "in time, the peer's line is found");
        let (files, _, overwrites, ..) =
            located_files(&root, &keys, &[], Instant::now(), Some((&state, "me")));
        assert_eq!(files.len(), 1, "the version is still sent");
        assert!(overwrites.is_empty(), "{overwrites:?}");
        let _ = fs::remove_dir_all(&base);
    }
}
