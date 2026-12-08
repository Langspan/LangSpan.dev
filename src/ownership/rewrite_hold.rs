use super::{attribution::is_live, liveness::live_in, uncommitted::still_changed};
use crate::{hosts::port::Config, ids::is_own, ownership::journal, shell::Snapshot};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Instant,
};

pub(crate) enum Assessment {
    NoOtherWriters,
    NoLiveWriters,
    Unavailable(crate::Error),
    AlreadyHeld(usize),
    Hold(BTreeMap<String, BTreeSet<String>>),
}

pub(crate) fn assess(
    config: &Config,
    me: &str,
    before: &Snapshot,
    reached: impl Fn(&str) -> bool,
    deadline: Instant,
) -> Assessment {
    // Another session's journaled write of a file that still differs from
    // `HEAD`: perhaps its uncommitted change.
    let entries = journal::entries(&config.state_dir, &config.root);
    let mut candidates: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for entry in &entries {
        if !is_own(me, &entry.session_id)
            && before.files.contains_key(&entry.path)
            && reached(&entry.path)
        {
            candidates
                .entry(entry.session_id.clone())
                .or_default()
                .insert(entry.path.clone());
        }
    }
    if candidates.is_empty() {
        return Assessment::NoOtherWriters;
    }
    let live = match live_in(&config.state_dir, &config.workspace_id, deadline) {
        Ok(live) => live,
        Err(error) => return Assessment::Unavailable(error),
    };
    candidates.retain(|session, _| is_live(&live, session));
    // The journal keeps writes a commit through Git has since taken: a
    // session is named for a file only while its lines are still among the
    // file's changes from `HEAD` (the review of #142).
    let mut changes = BTreeMap::new();
    for (session, paths) in &mut candidates {
        paths.retain(|path| {
            let changed = changes.entry(path.clone()).or_insert_with(|| {
                journal::uncommitted_lines(&config.root, path, before.head.as_deref(), deadline)
            });
            still_changed(me, session, path, &entries, changed.as_ref())
        });
    }
    candidates.retain(|_, paths| !paths.is_empty());
    if candidates.is_empty() {
        return Assessment::NoLiveWriters;
    }
    let mut fields = vec![me.to_owned()];
    for (session, paths) in &candidates {
        fields.extend(paths.iter().map(|path| format!("{session}\0{path}")));
    }
    let fields: Vec<&str> = fields.iter().map(String::as_str).collect();
    let fingerprint = crate::ids::wire_id("rewrite-held", &fields);
    if journal::told(&config.state_dir, me, &fingerprint) {
        return Assessment::AlreadyHeld(candidates.values().map(BTreeSet::len).sum());
    }
    Assessment::Hold(candidates)
}
