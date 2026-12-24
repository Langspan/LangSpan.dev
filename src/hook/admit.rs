#[cfg(all(test, unix))]
mod semantic_wait_tests;

use super::*;

/// How often a waiting hook asks whether the holder is gone.
const WAIT_POLL: Duration = Duration::from_millis(20);

#[cfg(debug_assertions)]
fn conflict_wait_from(wait_ms: u32, override_ms: Option<&str>) -> Duration {
    override_ms
        .and_then(|text| text.trim().parse::<u64>().ok())
        .filter(|ms| (1..=30_000).contains(ms))
        .map_or_else(
            || Duration::from_millis(u64::from(wait_ms)),
            Duration::from_millis,
        )
}

#[cfg(debug_assertions)]
fn conflict_wait(wait_ms: u32) -> Duration {
    conflict_wait_from(
        wait_ms,
        std::env::var("LANGSPAN_TEST_CONFLICT_WAIT_MS")
            .ok()
            .as_deref(),
    )
}

#[cfg(not(debug_assertions))]
fn conflict_wait(wait_ms: u32) -> Duration {
    Duration::from_millis(u64::from(wait_ms))
}

/// A wait for a current holder that ended with the holder gone.
struct Waited {
    waited: Duration,
    /// The holder the wait saw last.
    holder: Option<String>,
}

struct Waiting {
    holders: Vec<Conflict>,
    semantic_summary: Option<String>,
}

fn waiting_on(admitted: &Result<Response, Failure>) -> Option<Waiting> {
    match admitted {
        Ok(Response {
            outcome: Outcome::Conflict { holders, .. },
            replayed: false,
            ..
        }) => Some(Waiting {
            holders: holders.clone(),
            semantic_summary: None,
        }),
        Ok(Response {
            outcome:
                Outcome::SemanticConflict {
                    holder_session_id,
                    holder_scope,
                    summary,
                    ..
                },
            replayed: false,
            ..
        }) => Some(Waiting {
            holders: vec![Conflict {
                exclusive_files: false,
                lease_id: holder_session_id.clone(),
                session_id: holder_session_id.clone(),
                paths: vec![holder_scope.clone()],
                regions: Vec::new(),
            }],
            semantic_summary: Some(summary.clone()),
        }),
        _ => None,
    }
}

struct WaitingWrite<'a> {
    ids: &'a Identities,
    operation: &'a langspan_core::ToolIdentity,
    keys: &'a [String],
    edits: &'a [(String, crate::regions::Edit)],
}

impl WaitingWrite<'_> {
    fn locate(&self, session: &Session<'_>, until: Instant) -> crate::ownership::worktree::Located {
        let mut located = located_files(
            session.root,
            self.keys,
            self.edits,
            until,
            Some((&session.config.state_dir, &self.ids.session_id)),
        );
        (located.2, located.4) = fitted(session.config, located.2, until);
        located
    }
}

struct AdmissionAttempt {
    request: String,
    revalidated: Vec<langspan_core::ObservedFile>,
    admitted: Result<Response, Failure>,
    waited: Option<Waited>,
}

enum WaitEnd {
    /// The policy is `refuse`: refused at once, as without a policy.
    NotWaited,
    /// The holder is gone and the files are as they were: ask again.
    Released(Waited),
    /// Refused, or no decision, after the wait.
    Decided(Reply),
}

impl Session<'_> {
    pub(super) fn pre(
        &mut self,
        ids: &Identities,
        operation: &langspan_core::ToolIdentity,
        keys: Vec<String>,
        (edits, contents): Writes,
        snapshot_unknown: bool,
        break_check: BreakCheck,
    ) -> Reply {
        let half = self
            .deadline
            .checked_sub(self.config.budget / 2)
            .unwrap_or(self.deadline);
        let (git_ignored, unchecked) = super::swarm::git_ignored(self.root, &keys, half);
        let write = WaitingWrite {
            ids,
            operation,
            keys: &keys,
            edits,
        };
        let mut located = write.locate(self, half);
        let calls = self.written_calls(&keys, edits, contents);
        let attached = self.attach(ids).map(drop);
        let (whole_file, started) =
            self.unread_whole_files(ids, &located.0, half, (edits, contents));
        let called = called_names(&calls);
        let admit = |request_id: String,
                     (base, regions, overwrites, ..): &crate::ownership::worktree::Located,
                     revalidated_from: Vec<langspan_core::ObservedFile>| {
            self.call(
                request_id,
                Command::AdmitTool {
                    session_id: ids.session_id.clone(),
                    paths: keys.clone(),
                    ttl_ms: self.config.ttl_ms,
                    operation: operation.clone(),
                    base: base.clone(),
                    regions: regions.clone(),
                    exclusive_files: true,
                    revalidated_from,
                    overwrites: overwrites.clone(),
                    whole_file: whole_file.clone(),
                    keys: Vec::new(),
                    called: called.clone(),
                    git_ignored: git_ignored.clone(),
                },
            )
        };
        let attached_base = attached.is_ok().then_some(located.0.as_slice());
        let proposal = (operation.input_digest.as_str(), attached_base);
        let hold_notes = match self.holds(ids, &keys, (edits, contents), break_check, proposal) {
            Ok(held) => return held,
            Err(notes) => notes,
        };
        if let Some(kept) = super::wait::kept_refusal(&self.config.state_dir, &ids.operation_id) {
            return kept;
        }
        let AdmissionAttempt {
            request,
            revalidated,
            admitted,
            waited,
        } = match self.admit_with_wait(write, &mut located, attached, admit) {
            Ok(attempt) => attempt,
            Err(reply) => return reply,
        };
        let (base, regions, _, _, unsure) = located;
        let mut reply = match admitted.and_then(|r| self.check_replayed_write(r, ids, &keys)) {
            Err(failure) => replaced_write(&failure).unwrap_or_else(|| failure_reply(failure)),
            Ok(response) => match response.outcome {
                Outcome::Admitted { lease } if response.lease_valid == Some(true) => {
                    let mut detail = if lease.base_unknown.is_empty() {
                        format!("admission {}; source version current", lease.lease_id)
                    } else {
                        format!(
                            "admission {}; source version not compared for {} file(s)",
                            lease.lease_id,
                            lease.base_unknown.len()
                        )
                    };
                    if snapshot_unknown && !lease.base_unknown.is_empty() {
                        let seen: Vec<_> = base
                            .into_iter()
                            .filter(|file| lease.base_unknown.contains(&file.path))
                            .collect();
                        detail.push_str(&match self.record_source(
                            ids,
                            seen,
                            langspan_core::SourceOrigin::Snapshot,
                        ) {
                            Ok(0) => "; no version could be read to record".into(),
                            Ok(count) => format!(
                                "; {count} recorded as seen now, so later edits are compared"
                            ),
                            Err(failure) => {
                                format!("; not recorded as seen: {}", failure_reply(failure).detail)
                            }
                        });
                    }
                    let mut reply = Reply::none("admitted", detail);
                    if let BreakCheck::Now = break_check
                        && let Some(alert) = self.break_alert(ids, calls)
                    {
                        add_alert(&mut reply, "PreToolUse", alert);
                    }
                    if let Some(wait) = &waited {
                        if let Err(why) = super::wait::mark(
                            &self.config.state_dir,
                            &ids.operation_id,
                            &request,
                            &revalidated,
                        ) {
                            reply
                                .detail
                                .push_str(&format!("; post-tool run not told of the wait: {why}"));
                        }
                        reply.detail.push_str(&format!(
                            "; after waiting {} ms for the holder",
                            wait.waited.as_millis()
                        ));
                    }
                    reply
                }
                Outcome::Admitted { lease } => Reply::none(
                    "unknown",
                    format!(
                        "admission {} is no longer current; no decision",
                        lease.lease_id
                    ),
                ),
                Outcome::Conflict { holders, .. } if !response.replayed => match &waited {
                    Some(wait) => deny_after_wait(&holders, &regions, wait.waited),
                    None => deny(&holders, &regions),
                },
                Outcome::StaleBase { stale, .. } => {
                    deny_stale_unread(&stale, (&whole_file, &started), &ids.session_id, |path| {
                        crate::shell::change_note(&self.config.state_dir, self.root, path)
                    })
                }
                Outcome::UnreadLines { lines } => deny_unread(&lines),
                Outcome::InterfaceHeld { changes } => deny_interface(&changes),
                Outcome::SemanticConflict { summary, .. } => deny_sem(response.replayed, &summary),
                Outcome::LeadWrite {
                    swarm_id,
                    paths,
                    workers,
                    waits,
                    starting,
                } => super::swarm::deny_lead(
                    &super::swarm::LeadWrite {
                        swarm_id: &swarm_id,
                        paths: &paths,
                        workers: &workers,
                        waits: &waits,
                        starting: &starting,
                        unchecked: &unchecked,
                    },
                    &self.config.workspace_id,
                    &ids.session_id,
                ),
                Outcome::Conflict { .. } => Reply::none(
                    "unknown",
                    "historical conflict; retry as a new tool attempt",
                ),
                other => Reply::none("unknown", format!("unexpected outcome {other:?}")),
            },
        };
        if let Some(wait) = waited {
            let result = match reply.coverage {
                "admitted" => Some(langspan_core::WaitResult::Admitted),
                "denied" => Some(langspan_core::WaitResult::RefusedConflict),
                "denied_stale" => Some(langspan_core::WaitResult::RefusedStale),
                "denied_unread" => Some(langspan_core::WaitResult::RefusedUnread),
                _ => None,
            };
            if let Some(result) = result {
                self.record_wait(ids, operation, &keys, &wait, result, Vec::new());
            }
        }
        say_unsure(&mut reply, unsure);
        let notes = hold_notes.iter().flat_map(|note| ["; ", note.as_str()]);
        reply.detail.extend(notes);
        reply
    }

    fn admit_with_wait(
        &self,
        write: WaitingWrite<'_>,
        located: &mut crate::ownership::worktree::Located,
        attached: Result<(), Failure>,
        admit: impl Fn(
            String,
            &crate::ownership::worktree::Located,
            Vec<langspan_core::ObservedFile>,
        ) -> Result<Response, Failure>,
    ) -> Result<AdmissionAttempt, Reply> {
        let WaitingWrite {
            ids,
            operation,
            keys,
            edits,
        } = write;
        let (mut request, mut revalidated) =
            super::wait::prior(&self.config.state_dir, &ids.operation_id, &ids.admit);
        let mut admitted =
            attached.and_then(|()| admit(request.clone(), located, revalidated.clone()));
        let mut waited: Option<Waited> = None;
        let original_base = located.0.clone();
        let original_text = std::mem::take(&mut located.3);
        let started_wait = Instant::now();
        while let Some(waiting) = waiting_on(&admitted) {
            match self.wait_for_holders(
                ids,
                operation,
                keys,
                &located.0,
                &located.1,
                &waiting,
                started_wait,
            ) {
                WaitEnd::NotWaited => break,
                WaitEnd::Decided(reply) => return Err(self.keep_refusal(ids, reply)),
                WaitEnd::Released(wait) => {
                    loop {
                        let left = self.deadline.saturating_duration_since(Instant::now());
                        *located = write.locate(self, Instant::now() + left / 2);
                        let (changed, unreadable) =
                            changed_while_waiting(&original_base, &located.0, &wait);
                        let (safe, stale): (Vec<_>, _) = changed.into_iter().partition(|file| {
                            waiting.semantic_summary.is_none()
                                && original_text
                                    .get(&file.path)
                                    .zip(located.3.get(&file.path))
                                    .zip(edits.iter().find(|(path, _)| path == &file.path))
                                    .is_some_and(|((before, after), (_, edit))| {
                                        crate::regions::survives_wait(before, after, edit)
                                    })
                        });
                        if !stale.is_empty() || !unreadable.is_empty() {
                            let reply = self
                                .stale_after_wait(ids, operation, keys, &wait, stale, unreadable);
                            return Err(self.keep_refusal(ids, reply));
                        }
                        revalidated = safe
                            .into_iter()
                            .map(|file| langspan_core::ObservedFile {
                                path: file.path,
                                state: file.read,
                            })
                            .collect();
                        request = crate::ids::admission_id(&request);
                        admitted = admit(request.clone(), located, revalidated.clone());
                        let Ok(Response {
                            outcome: Outcome::Admitted { lease },
                            lease_valid: Some(true),
                            ..
                        }) = &admitted
                        else {
                            break;
                        };
                        if observed_files(self.root, keys) == located.0 {
                            break;
                        }
                        let release = self.call(
                            crate::ids::wire_id("release", &[&request]),
                            Command::Complete {
                                session_id: ids.session_id.clone(),
                                lease_id: lease.lease_id.clone(),
                            },
                        );
                        if release.is_err() || Instant::now() >= self.deadline {
                            return Err(self.keep_refusal(
                                ids,
                                deny_after_wait(
                                    &waiting.holders,
                                    &located.1,
                                    started_wait.elapsed(),
                                ),
                            ));
                        }
                    }
                    waited = Some(wait);
                }
            }
        }
        Ok(AdmissionAttempt {
            request,
            revalidated,
            admitted,
            waited,
        })
    }

    fn unread_whole_files(
        &self,
        ids: &Identities,
        base: &[langspan_core::ObservedFile],
        deadline: Instant,
        (edits, contents): Writes,
    ) -> (Vec<String>, Vec<(String, Option<String>)>) {
        use super::baseline::Since;
        let sessions: Vec<&str> = [Some(ids.session_id.as_str()), self.parent]
            .into_iter()
            .flatten()
            .collect();
        let mut whole_file = whole_file_paths(edits, contents);
        let mut started = Vec::new();
        whole_file.retain(|path| {
            let Some(file) = base.iter().find(|file| &file.path == path) else {
                return true;
            };
            let dirs = (self.config.state_dir.as_path(), self.root);
            let by = ids.operation_id.as_str();
            match super::baseline::since_start(dirs, (&sessions, by), file, deadline) {
                Since::Unchanged => false,
                Since::Changed(peer) => {
                    started.push((path.clone(), peer));
                    true
                }
                Since::Unknown => true,
            }
        });
        (whole_file, started)
    }

    fn check_replayed_write(
        &self,
        reply: Response,
        ids: &Identities,
        keys: &[String],
    ) -> Result<Response, Failure> {
        if reply.replayed
            && reply.lease_valid != Some(true)
            && matches!(
                reply.outcome,
                Outcome::Admitted { .. }
                    | Outcome::Conflict { .. }
                    | Outcome::SemanticConflict { .. }
            )
        {
            self.call(
                "read".into(),
                Command::Holders {
                    session_id: ids.session_id.clone(),
                    paths: keys.to_vec(),
                    base: Vec::new(),
                    regions: Vec::new(),
                },
            )?;
        }
        Ok(reply)
    }

    /// Keep a wait's refusal, so the same call delivered again gets it back,
    /// not "historical conflict": the files have changed since, so asking the
    /// coordinator again would not replay it (issue #244).
    fn keep_refusal(&self, ids: &Identities, reply: Reply) -> Reply {
        super::wait::keep_refusal(&self.config.state_dir, &ids.operation_id, &reply);
        reply
    }

    /// Wait for the holders of `keys` to end their admissions, within the
    /// workspace's wait and half of what is left of this run's budget, then
    /// compare each file's version on disk with `base`.
    #[allow(clippy::too_many_arguments)]
    fn wait_for_holders(
        &self,
        ids: &Identities,
        operation: &langspan_core::ToolIdentity,
        keys: &[String],
        base: &[langspan_core::ObservedFile],
        regions: &[langspan_core::PathRegions],
        waiting: &Waiting,
        started: Instant,
    ) -> WaitEnd {
        let wait_ms = self.policy_wait_ms();
        let disjoint = waiting.semantic_summary.is_none()
            && langspan_core::disjoint_holders(&waiting.holders, regions);
        let native_write = waiting.holders.iter().all(|holder| holder.exclusive_files);
        let wait_ms = if disjoint && wait_ms == 0 {
            langspan_core::DEFAULT_WAIT_MS
        } else {
            wait_ms
        };
        if wait_ms == 0 {
            return WaitEnd::NotWaited;
        }
        let left = self.deadline.saturating_duration_since(started);
        let until = started + conflict_wait(wait_ms).min(left / 2);
        let mut holders = waiting.holders.clone();
        let mut holder = holders.first().map(|holder| holder.session_id.clone());
        while !holders.is_empty() {
            let now = Instant::now();
            if now >= until {
                break;
            }
            crate::process::bounded::wait_for_deadline((now + WAIT_POLL).min(until));
            match self.call(
                "read".into(),
                Command::Holders {
                    session_id: ids.session_id.clone(),
                    paths: keys.to_vec(),
                    base: base.to_vec(),
                    regions: Vec::new(),
                },
            ) {
                Ok(Response {
                    outcome: Outcome::Holders { holders: now },
                    ..
                }) => {
                    holders = now;
                    if let Some(first) = holders.first() {
                        holder = Some(first.session_id.clone());
                    }
                }
                Ok(other) => {
                    return WaitEnd::Decided(Reply::none(
                        "unknown",
                        format!("unexpected outcome {:?} while waiting", other.outcome),
                    ));
                }
                // The coordinator no longer takes a path that became a
                // directory: refused below as unreadable, holder or not.
                Err(Failure::Rejected(_))
                    if base
                        .iter()
                        .any(|file| file_state(self.root, &file.path).is_none()) =>
                {
                    holders.clear();
                }
                // A failed poll cannot establish that a known writer finished.
                Err(_) if native_write => break,
                Err(failure) => {
                    let mut reply =
                        replaced_write(&failure).unwrap_or_else(|| failure_reply(failure));
                    reply.detail = format!(
                        "{} after waiting {} ms for the holder",
                        reply.detail,
                        started.elapsed().as_millis()
                    );
                    crate::text::log_line::log_json(
                        &json!({"event":"wait_unavailable", "coverage":reply.coverage, "waited_ms":started.elapsed().as_millis() as u64}),
                    );
                    return WaitEnd::Decided(reply);
                }
            }
        }
        let wait = Waited {
            waited: started.elapsed(),
            holder,
        };
        if !holders.is_empty() {
            let reply = denial_after_wait(
                waiting.semantic_summary.as_deref(),
                &holders,
                regions,
                &wait,
            );
            self.record_wait(
                ids,
                operation,
                keys,
                &wait,
                langspan_core::WaitResult::RefusedConflict,
                Vec::new(),
            );
            return WaitEnd::Decided(reply);
        }
        WaitEnd::Released(wait)
    }

    fn stale_after_wait(
        &self,
        ids: &Identities,
        operation: &langspan_core::ToolIdentity,
        keys: &[String],
        wait: &Waited,
        changed: Vec<langspan_core::StaleFile>,
        unreadable: Vec<String>,
    ) -> Reply {
        let mut reply = deny_stale_with(
            &changed,
            &unreadable,
            &ids.session_id,
            |path| crate::shell::change_note(&self.config.state_dir, self.root, path),
            &format!(
                "These files changed while this edit waited {} ms for the session holding them.",
                wait.waited.as_millis()
            ),
        );
        let result = if unreadable.is_empty() {
            reply.detail = "file changed while this edit waited for its holder".into();
            langspan_core::WaitResult::RefusedStale
        } else {
            reply.detail = format!(
                "{} could not be read again after this edit waited for its holder",
                unreadable.join(", ")
            );
            langspan_core::WaitResult::RefusedUnreadable
        };
        let now = changed
            .into_iter()
            .map(|file| langspan_core::ObservedFile {
                path: file.path,
                state: file.current,
            })
            .collect();
        self.record_wait(ids, operation, keys, wait, result, now);
        reply
    }

    fn policy_wait_ms(&self) -> u32 {
        match self.call(
            "read".into(),
            Command::Policy {
                workspace_id: self.config.workspace_id.clone(),
            },
        ) {
            Ok(Response {
                outcome: Outcome::Policy { rows, .. },
                ..
            }) => rows
                .iter()
                .find(|row| row.case == langspan_core::PolicyCase::Conflict)
                .map_or(0, |row| row.wait_ms),
            _ => 0,
        }
    }

    /// Record how a wait ended. A failure leaves the wait unrecorded and is
    /// logged; the decision stands.
    fn record_wait(
        &self,
        ids: &Identities,
        operation: &langspan_core::ToolIdentity,
        keys: &[String],
        wait: &Waited,
        result: langspan_core::WaitResult,
        changed: Vec<langspan_core::ObservedFile>,
    ) {
        if let Err(failure) = self.call(
            crate::ids::record_id(&ids.admit),
            Command::RecordWait {
                session_id: ids.session_id.clone(),
                paths: keys.to_vec(),
                holder_session_id: wait.holder.clone(),
                waited_ms: wait.waited.as_millis() as u64,
                result,
                changed,
                input_digest: Some(operation.input_digest.clone()),
            },
        ) {
            let diagnostic = failure_reply(failure);
            unrecorded(
                &mut std::io::stderr().lock(),
                diagnostic.coverage,
                &diagnostic.detail,
            );
        }
    }

    /// The break check of a write about to land (ADR 0029): the calls it
    /// writes (`written_calls`), checked by the daemon against interface
    /// notices from other live sessions. `None` when the write has no call
    /// to check. Otherwise the alert, if any, and a note for the hook's
    /// diagnostic. Any failure is a note, never a decision.
    pub(super) fn break_alert(
        &self,
        ids: &Identities,
        calls: Result<Vec<langspan_core::CallSite>, String>,
    ) -> Option<(Option<String>, String)> {
        match calls {
            Err(note) => Some((None, note)),
            Ok(calls) if calls.is_empty() => None,
            Ok(calls) => Some(self.checked_calls(ids, calls)),
        }
    }

    /// The calls a write puts in its files of a supported language, at
    /// most `MAX_CALL_SITES`. It starts only while a quarter of the budget
    /// remains; `Err` is a note: too little of the budget left.
    pub(super) fn written_calls(
        &self,
        keys: &[String],
        edits: &[(String, crate::regions::Edit)],
        contents: &[(String, String)],
    ) -> Result<Vec<langspan_core::CallSite>, String> {
        let start_by = self.break_start_by();
        let mut calls = Vec::new();
        for key in keys.iter().take(BREAK_FILES) {
            if langspan_graph::Language::for_path(key).is_none() {
                continue;
            }
            let Some((content, lines)) = self.written_text(key, edits, contents, None) else {
                continue;
            };
            if Instant::now() >= start_by {
                return Err(BREAK_LATE.into());
            }
            let room = langspan_core::MAX_CALL_SITES - calls.len();
            calls.extend(crate::regions::breaks::call_sites(
                key,
                &content,
                lines.as_ref(),
                room,
            ));
            if calls.len() >= langspan_core::MAX_CALL_SITES {
                break;
            }
        }
        Ok(calls)
    }

    /// The whole text a write leaves in `key`, and for an edit of an
    /// existing file the lines it writes. `None` when it cannot be built.
    pub(super) fn written_text(
        &self,
        key: &str,
        edits: &[(String, crate::regions::Edit)],
        contents: &[(String, String)],
        original: Option<&[u8]>,
    ) -> Option<(String, Option<std::collections::BTreeSet<u32>>)> {
        match contents.iter().find(|(path, _)| path == key) {
            Some((_, content)) => Some((content.clone(), None)),
            None => edits
                .iter()
                .find(|(path, _)| path == key)
                .and_then(|(_, edit)| {
                    if let crate::regions::Edit::Write(content) = edit {
                        return Some((content.clone(), None));
                    }
                    let disk;
                    let bytes = match original {
                        Some(bytes) => bytes,
                        None => {
                            disk = file_content(self.root, key)??;
                            &disk
                        }
                    };
                    let text = std::str::from_utf8(bytes).ok()?;
                    let (content, lines) = match edit {
                        crate::regions::Edit::Replace(list) => {
                            crate::regions::breaks::replaced(text, list)?
                        }
                        crate::regions::Edit::Hunks(hunks) => {
                            crate::regions::breaks::patched(text, hunks)?
                        }
                        crate::regions::Edit::Write(_) => return None,
                    };
                    Some((content, Some(lines)))
                }),
        }
    }

    /// The break check starts only while a quarter of the budget remains.
    fn break_start_by(&self) -> Instant {
        self.deadline
            .checked_sub(self.config.budget / 4)
            .unwrap_or(self.deadline)
    }

    /// The daemon's check of `calls` against other live sessions' interface
    /// notices: the alert, if any, and a note for the diagnostic.
    fn checked_calls(
        &self,
        ids: &Identities,
        calls: Vec<langspan_core::CallSite>,
    ) -> (Option<String>, String) {
        if Instant::now() >= self.break_start_by() {
            return (None, BREAK_LATE.into());
        }
        let checked = self.call(
            wire_id("break-check", &[self.source, &ids.operation_id]),
            Command::CheckCalls {
                session_id: ids.session_id.clone(),
                calls,
                renamed: Vec::new(),
            },
        );
        match checked.map(|response| response.outcome) {
            Ok(Outcome::CallBreaks { ready: false, .. }) => (
                None,
                "break check skipped: the source index is not ready".into(),
            ),
            Ok(Outcome::CallBreaks { breaks, .. }) if breaks.is_empty() => {
                (None, "break check: no call breaks".into())
            }
            Ok(Outcome::CallBreaks { breaks, .. }) => match crate::regions::breaks::render(&breaks)
            {
                Some(text) => (
                    Some(text),
                    format!("break alert for {} call(s)", breaks.len()),
                ),
                None => (None, "break alert did not fit".into()),
            },
            Ok(other) => (None, format!("break check: unexpected outcome {other:?}")),
            Err(failure) => (
                None,
                format!("break check unavailable: {}", failure_reply(failure).detail),
            ),
        }
    }
}

/// Files of one write checked for call breaks, at most.
pub(super) const BREAK_FILES: usize = 8;
const UNSURE_WRITERS: &str = "LangSpan: many sessions wrote in this file and the coordinator did not say which still work, so this edit may change lines of a live one. Read the file and `git diff` it before you edit.";
const BREAK_LATE: &str = "break check skipped: too little of the hook budget left";

/// Say `why` the written lines were cut without knowing who is live.
fn say_unsure(reply: &mut Reply, why: Option<String>) {
    let Some(why) = why else { return };
    let told = (reply.coverage == "admitted").then(|| UNSURE_WRITERS.to_owned());
    let note = format!("not every writer of these lines was compared: {why}");
    add_alert(reply, "PreToolUse", (told, note));
}

/// Add a break check's note to the diagnostic and its alert, if any, to the
/// model's context of the reply for `event`, after any context the reply
/// already holds. Never a decision.
pub(super) fn add_alert(reply: &mut Reply, event: &str, (context, note): (Option<String>, String)) {
    reply.detail.push_str("; ");
    reply.detail.push_str(&note);
    let Some(context) = context else {
        return;
    };
    let held = serde_json::from_str::<Value>(&reply.stdout)
        .ok()
        .and_then(|value| {
            value["hookSpecificOutput"]["additionalContext"]
                .as_str()
                .map(str::to_owned)
        });
    let context = match held {
        Some(held) => format!("{held}\n\n{context}"),
        None => context,
    };
    reply.stdout = json!({
        "hookSpecificOutput": {
            "hookEventName": event,
            "additionalContext": context,
        }
    })
    .to_string();
}

fn replaced_write(failure: &Failure) -> Option<Reply> {
    let Failure::Rejected(detail) = failure else {
        return None;
    };
    let (code, reason) = detail.split_once(": ")?;
    (code == ErrorCode::SessionReplaced.as_str()).then(|| Reply {
        stdout: json!({
            "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "deny",
                "permissionDecisionReason": reason,
            }
        })
        .to_string(),
        ..Reply::none("denied_replaced", reason)
    })
}

/// The distinct call names a write puts in its files.
fn called_names(calls: &Result<Vec<langspan_core::CallSite>, String>) -> Vec<String> {
    let mut called: Vec<String> = calls.iter().flatten().map(|c| c.name.clone()).collect();
    called.sort_unstable();
    called.dedup();
    called
}

/// Paths a write replaces whole: `Edit::Write`, or a Codex add/delete in
/// `contents`. Marked on `AdmitTool` so an unread present file is refused.
pub(super) fn whole_file_paths(
    edits: &[(String, crate::regions::Edit)],
    contents: &[(String, String)],
) -> Vec<String> {
    let mut whole_file: Vec<String> = edits
        .iter()
        .filter(|(_, edit)| matches!(edit, crate::regions::Edit::Write(_)))
        .map(|(path, _)| path.clone())
        .collect();
    for (path, _) in contents {
        if !whole_file.iter().any(|kept| kept == path) {
            whole_file.push(path.clone());
        }
    }
    whole_file.sort_unstable();
    whole_file.dedup();
    whole_file
}

/// The files of `base` whose version on disk changed while the edit waited,
/// and those that can no longer be read (now a symlink, a directory or over
/// the size bound): the version the edit was planned against is gone, so
/// they are refused too (review follow-up #244).
fn changed_while_waiting(
    base: &[langspan_core::ObservedFile],
    current: &[langspan_core::ObservedFile],
    wait: &Waited,
) -> (Vec<langspan_core::StaleFile>, Vec<String>) {
    let mut changed = Vec::new();
    let mut unreadable = Vec::new();
    for file in base {
        let Some(now) = current.iter().find(|now| now.path == file.path) else {
            unreadable.push(file.path.clone());
            continue;
        };
        if now.state != file.state {
            changed.push(langspan_core::StaleFile {
                path: file.path.clone(),
                read: file.state.clone(),
                current: now.state.clone(),
                changed_by: wait.holder.clone(),
            });
        }
    }
    (changed, unreadable)
}

fn denial_after_wait(
    summary: Option<&str>,
    holders: &[Conflict],
    regions: &[langspan_core::PathRegions],
    wait: &Waited,
) -> Reply {
    let Some(summary) = summary else {
        return deny_after_wait(holders, regions, wait.waited);
    };
    let mut reply = deny_semantic(&format!(
        "{summary} This edit waited {} ms for the holder.",
        wait.waited.as_millis()
    ));
    reply.detail = format!(
        "direct dependent of a held exported symbol after waiting {} ms",
        wait.waited.as_millis()
    );
    reply
}

fn deny_sem(replayed: bool, summary: &str) -> Reply {
    if replayed {
        Reply::none(
            "unknown",
            "historical semantic conflict; retry as a new tool attempt",
        )
    } else {
        deny_semantic(summary)
    }
}

fn unrecorded(out: &mut impl std::io::Write, coverage: &str, detail: &str) {
    let _ = crate::text::log_line::write_json_line(
        out,
        &json!({"event":"wait_unrecorded", "coverage":coverage, "detail":detail}),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_replaced_sessions_write_sends_the_host_a_denial() {
        let failure = Failure::Rejected("session_replaced: worker restarted".into());
        let reply = replaced_write(&failure).unwrap();
        let output: Value = serde_json::from_str(&reply.stdout).expect("host decision JSON");
        let decision = &output["hookSpecificOutput"];
        assert_eq!(decision["hookEventName"], "PreToolUse");
        assert_eq!(decision["permissionDecision"], "deny");
    }

    #[test]
    fn a_wait_unrecorded_record_reaches_stderr_in_one_write() {
        let mut out = crate::text::log_line::recorder::WriteRecorder::default();
        let detail = "the coordinator did not answer within its deadline; ".repeat(5);
        unrecorded(&mut out, "timeout", &detail);
        assert_eq!(
            out.single_line(),
            json!({"event":"wait_unrecorded", "coverage":"timeout", "detail":detail})
        );
    }

    #[test]
    fn conflict_wait_uses_the_configured_wait_and_bounds_the_debug_override() {
        assert_eq!(langspan_core::MAX_WAIT_MS, 2_000);
        #[cfg(debug_assertions)]
        {
            assert_eq!(
                conflict_wait_from(2_000, None),
                Duration::from_millis(2_000)
            );
            assert_eq!(conflict_wait_from(300, None), Duration::from_millis(300));
            assert_eq!(
                conflict_wait_from(2_000, Some("")),
                Duration::from_millis(2_000)
            );
            assert_eq!(
                conflict_wait_from(2_000, Some("0")),
                Duration::from_millis(2_000)
            );
            assert_eq!(
                conflict_wait_from(2_000, Some("30001")),
                Duration::from_millis(2_000)
            );
            assert_eq!(
                conflict_wait_from(2_000, Some("abc")),
                Duration::from_millis(2_000)
            );
            assert_eq!(
                conflict_wait_from(2_000, Some("1")),
                Duration::from_millis(1)
            );
            assert_eq!(
                conflict_wait_from(2_000, Some("20000")),
                Duration::from_millis(20_000)
            );
            assert_eq!(
                conflict_wait_from(2_000, Some("30000")),
                Duration::from_millis(30_000)
            );
            if std::env::var_os("LANGSPAN_TEST_CONFLICT_WAIT_MS").is_none() {
                assert_eq!(conflict_wait(2_000), Duration::from_millis(2_000));
            }
        }
        #[cfg(not(debug_assertions))]
        {
            assert_eq!(conflict_wait(2_000), Duration::from_millis(2_000));
            assert_eq!(conflict_wait(300), Duration::from_millis(300));
        }
    }

    #[cfg(unix)]
    #[test]
    fn pre_treats_replayed_semantic_conflict_as_historical_not_current_deny() {
        use std::io::{BufRead, BufReader, Write};
        use std::os::unix::fs::PermissionsExt;
        use std::os::unix::net::UnixListener;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

        static NEXT: AtomicU64 = AtomicU64::new(0);
        let run = |replayed: bool| -> (Reply, bool) {
            let base = std::env::temp_dir().join(format!(
                "ls-sem-hook-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let state = base.join("state");
            let work = base.join("work");
            fs::create_dir_all(&work).unwrap();
            crate::fs::local::private_directory(&state).unwrap();
            fs::write(work.join("src_status.rs"), "pub fn run() {}\n").unwrap();
            let sock = state.join("daemon.sock");
            let listener = UnixListener::bind(&sock).unwrap();
            fs::set_permissions(&sock, fs::Permissions::from_mode(0o600)).unwrap();
            let checked_holders = Arc::new(AtomicBool::new(false));
            let checked_flag = Arc::clone(&checked_holders);
            let done = Arc::new(AtomicBool::new(false));
            let stop = Arc::clone(&done);
            let server = std::thread::spawn(move || {
                for incoming in listener.incoming() {
                    let Ok(mut stream) = incoming else { break };
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let mut line = String::new();
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        continue;
                    }
                    let req: Request = serde_json::from_str(&line).unwrap();
                    let (outcome, reply_replayed) = match &req.command {
                        Command::WorkspaceRegister { workspace_id, root } => (
                            Outcome::Workspace {
                                workspace: langspan_core::Workspace {
                                    workspace_id: workspace_id.clone(),
                                    root: root.clone(),
                                    verified_overlaps: Vec::new(),
                                },
                            },
                            false,
                        ),
                        Command::SessionRegister {
                            session_id,
                            workspace_id,
                            ..
                        } => (
                            Outcome::Session {
                                session: langspan_core::Session {
                                    session_id: session_id.clone(),
                                    last_contact_wall_ms: 0,
                                    contact_origin_ms: None,
                                    workspace_id: workspace_id.clone(),
                                    generation: 1,
                                    parent: None,
                                    headless: false,
                                },
                            },
                            false,
                        ),
                        Command::SetPresence {
                            session_id,
                            shown,
                            window_ms,
                        } => (
                            Outcome::Presence {
                                session_id: session_id.clone(),
                                setting: langspan_core::PresenceSetting {
                                    shown: *shown,
                                    window_ms: *window_ms,
                                },
                            },
                            false,
                        ),
                        Command::ObserveSessionLiveness {
                            session_id,
                            process,
                            status,
                        } => (
                            Outcome::SessionLiveness {
                                liveness: langspan_core::SessionLiveness {
                                    session_id: session_id.clone(),
                                    process: process.clone(),
                                    status: *status,
                                    observed_at_ms: 1,
                                    generation: 1,
                                },
                            },
                            false,
                        ),
                        Command::Decisions { .. } => (
                            Outcome::Decisions {
                                decisions: Vec::new(),
                            },
                            false,
                        ),
                        Command::Policy { workspace_id } => (
                            Outcome::Policy {
                                workspace_id: workspace_id.clone(),
                                rows: vec![langspan_core::PolicyRow {
                                    case: langspan_core::PolicyCase::Conflict,
                                    policy: langspan_core::Policy::Refuse,
                                    configurable: true,
                                    wait_ms: 0,
                                }],
                            },
                            false,
                        ),
                        Command::AdmitTool { .. } => (
                            Outcome::SemanticConflict {
                                semantic_status: None,
                                holder_session_id: "claude-code.alice".into(),
                                symbol: "Clock".into(),
                                edge: langspan_core::SemanticEdge {
                                    relation: "uses".into(),
                                    symbol: "Clock".into(),
                                    hops: 1,
                                },
                                requested_scope: "src_status.rs".into(),
                                holder_scope: "src/core.rs".into(),
                                retry_after_ms: 80,
                                summary: "claude-code.alice holds exported symbol Clock in src/core.rs, which src_status.rs uses; retry after 80 ms or wait for release.".into(),
                            },
                            replayed,
                        ),
                        Command::Holders { .. } => {
                            checked_flag.store(true, Ordering::Relaxed);
                            (Outcome::Holders { holders: Vec::new() }, false)
                        }
                        other => panic!("unexpected command in hook test: {other:?}"),
                    };
                    let resp = Response {
                        version: req.version,
                        request_id: req.request_id,
                        replayed: reply_replayed,
                        generation: 1,
                        lease_valid: None,
                        outcome,
                    };
                    let bytes = crate::protocol::encode(&resp).unwrap();
                    let _ = stream.write_all(&bytes);
                }
            });
            let config = Config {
                state_dir: state.clone(),
                workspace_id: "ws".into(),
                root: fs::canonicalize(&work).unwrap(),
                ttl_ms: 30_000,
                budget: Duration::from_secs(4),
                share_prompt: false,
                code_briefing: false,
                presence: false,
                presence_window_ms: langspan_core::PRESENCE_WINDOW_MS,
                outline_reads: false,
                usage: false,
                vendor: Vendor::ClaudeCode,
                user_level: false,
                native_grok: false,
                registered: false,
            };
            let ids = identities_for("claude-code", "bob", "tool-1");
            let op = langspan_core::ToolIdentity {
                operation_id: ids.operation_id.clone(),
                source: "claude-code".into(),
                tool: "Edit".into(),
                input_digest: "a".repeat(64),
            };
            let mut session = Session::new(
                &config,
                Instant::now() + config.budget,
                "claude-code",
                None,
                true,
            );
            let reply = session.pre(
                &ids,
                &op,
                vec!["src_status.rs".into()],
                (&[], &[]),
                false,
                BreakCheck::Off,
            );
            done.store(true, Ordering::Relaxed);
            let _ = std::os::unix::net::UnixStream::connect(&sock);
            server.join().unwrap();
            let _ = fs::remove_dir_all(&base);
            (reply, checked_holders.load(Ordering::Relaxed))
        };

        let (fresh, fresh_checked) = run(false);
        assert_eq!(fresh.coverage, "denied_semantic");
        assert!(!fresh_checked);
        let fresh_out: Value = serde_json::from_str(&fresh.stdout).unwrap();
        assert_eq!(
            fresh_out["hookSpecificOutput"]["permissionDecision"],
            json!("deny")
        );

        let (replayed, replayed_checked) = run(true);
        assert_eq!(replayed.coverage, "unknown", "{replayed:?}");
        assert!(replayed.stdout.is_empty(), "{replayed:?}");
        assert!(
            replayed.detail.contains("historical"),
            "expected historical detail, got: {}",
            replayed.detail
        );
        assert!(replayed_checked);
    }
}
