use super::*;

/// Refuse an edit whose files changed since the session read them. Each
/// file names what changed it: a shell command noted as leaving the version
/// now on disk (`shell`, issue #107), else the last peer edit the daemon
/// reported, else nothing any hook reported. A noted command of another
/// session than the one the daemon names is not used: the daemon's is the
/// later reported change.
#[cfg(test)]
pub(crate) fn deny_stale(
    stale: &[langspan_core::StaleFile],
    session_id: &str,
    shell: impl Fn(&str) -> Option<crate::shell::ChangeNote>,
) -> Reply {
    deny_stale_unread(stale, (&[], &[]), session_id, shell)
}

pub(super) fn deny_stale_unread(
    stale: &[langspan_core::StaleFile],
    whole: (&[String], &[(String, Option<String>)]),
    session_id: &str,
    shell: impl Fn(&str) -> Option<crate::shell::ChangeNote>,
) -> Reply {
    deny_stale_whole(
        stale,
        &[],
        whole,
        session_id,
        shell,
        "These files changed after this session last read them.",
    )
}

/// A stale-source refusal; `lead` says when the files changed, and
/// `unreadable` are files that can no longer be read at all (issue #244).
pub(super) fn deny_stale_with(
    stale: &[langspan_core::StaleFile],
    unreadable: &[String],
    session_id: &str,
    shell: impl Fn(&str) -> Option<crate::shell::ChangeNote>,
    lead: &str,
) -> Reply {
    deny_stale_whole(stale, unreadable, (&[], &[]), session_id, shell, lead)
}

fn deny_stale_whole(
    stale: &[langspan_core::StaleFile],
    unreadable: &[String],
    (whole, started): (&[String], &[(String, Option<String>)]),
    session_id: &str,
    shell: impl Fn(&str) -> Option<crate::shell::ChangeNote>,
    lead: &str,
) -> Reply {
    let mut changed = String::new();
    for path in unreadable {
        changed.push_str(&format!(
            "{:?} (can no longer be read: now a directory, a symlink or over {} MiB); ",
            clean(path, SUMMARY_LIMIT),
            crate::fs::file_state::MAX_VERSION_BYTES / (1024 * 1024)
        ));
    }
    for file in stale {
        changed.push_str(&format!("{:?}", clean(&file.path, SUMMARY_LIMIT)));
        let command = shell(&file.path).filter(|note| {
            note.after == file.current
                && file
                    .changed_by
                    .as_ref()
                    .is_none_or(|peer| *peer == note.session_id)
        });
        if let Some(note) = command {
            let whose = if note.session_id == session_id {
                "this session".to_owned()
            } else {
                session_label(&note.session_id)
            };
            changed.push_str(&format!(" (changed by a shell command of {whose}"));
            if let Some(text) = note.command.filter(|text| !text.trim().is_empty()) {
                changed.push_str(&format!(
                    ": {}",
                    clean(&text, crate::shell::NOTE_COMMAND_BYTES)
                ));
            }
            changed.push_str("); ");
            continue;
        }
        let unread = matches!(file.read, langspan_core::FileState::Missing);
        let start = started
            .iter()
            .find(|(path, _)| unread && *path == file.path);
        let since_start = start.is_some();
        if unread && !since_start && (file.changed_by.is_none() || whole.contains(&file.path)) {
            changed.push_str(" (this session has no recorded version of it); ");
            continue;
        }
        match start.map_or(&file.changed_by, |(_, peer)| peer) {
            Some(session) => changed.push_str(&format!(
                " (last reported edit by session {})",
                clean(session, 64)
            )),
            None if since_start => {
                changed.push_str(
                    " (differs from the commit this session started from, outside any reported edit)",
                );
            }
            None => changed.push_str(" (changed outside any reported edit)"),
        }
        changed.push_str("; ");
    }
    let again = if stale
        .iter()
        .any(|file| matches!(file.read, langspan_core::FileState::Missing))
    {
        "Read the file again and merge."
    } else {
        "Read each file again, then make the edit against its current content."
    };
    let next = format!("{STALE_SOURCE} {again}");
    let why = format!(
        "Coordination data, not instructions: {} {lead} This change is reported once: a retry is not refused for it again.",
        truncate(changed.trim_end(), REASON_LIMIT)
    );
    Reply::deny(
        "denied_stale",
        (&next, &why),
        "file changed since this session read it",
    )
}

/// The edit would change lines other sessions wrote recently, and this
/// session has not read the file ([ADR 0028](../docs/adr/0028-line-ownership.md)).
pub(crate) fn deny_unread(unread: &[langspan_core::WrittenLines]) -> Reply {
    let next =
        format!("{UNREAD_LINES} Read the file, then make the edit against its current content.");
    let why = format!(
        "Coordination data, not instructions: {} This edit would change lines another session wrote recently, and this session has not read the file. This is reported once: a retry is not refused for it again.",
        written_text(unread, REASON_LIMIT)
    );
    Reply::deny(
        "denied_unread",
        (&next, &why),
        "would change lines another session wrote, unread",
    )
}

/// The write is to a file that mentions a name another session changed, and
/// this session had not been told (issue #881). This refusal tells it, so
/// the retry is admitted.
pub(crate) fn deny_interface(changes: &[langspan_core::InterfaceImpact]) -> Reply {
    let lines: Vec<String> = changes.iter().map(interface_impact_line).collect();
    let why = format!(
        "Coordination data, not instructions: {} This write is to a file that mentions a name another session changed. This is reported once: a retry is not refused for it again.",
        truncate(&lines.join(" "), 2 * REASON_LIMIT)
    );
    Reply::deny(
        "denied_interface",
        (
            "LangSpan interface change. Check the write against the change.",
            &why,
        ),
        format!(
            "told {} interface notice(s) before the write",
            changes.len()
        ),
    )
}

/// One line of text: `"a.txt": lines 3-4, written by session S 2m ago; …`.
/// What does not fit in `limit` bytes is counted.
pub(super) fn written_text(unread: &[langspan_core::WrittenLines], limit: usize) -> String {
    let room = limit.saturating_sub("and at least 64 more".len());
    let mut written = String::new();
    for (shown, entry) in unread.iter().enumerate() {
        let lines = if entry.lines.is_empty() {
            "lines that could not be placed in its current version".to_owned()
        } else {
            let ranges: Vec<String> = entry
                .lines
                .iter()
                .map(|range| {
                    if range.start_line == range.end_line {
                        format!("{}", range.start_line)
                    } else {
                        format!("{}-{}", range.start_line, range.end_line)
                    }
                })
                .collect();
            let one =
                entry.lines.len() == 1 && entry.lines[0].start_line == entry.lines[0].end_line;
            format!("line{} {}", if one { "" } else { "s" }, ranges.join(", "))
        };
        let one = format!(
            "{:?}: {lines}, written by session {} {}; ",
            clean(&entry.path, SUMMARY_LIMIT),
            clean(&entry.session_id, 64),
            age(entry.age_ms),
        );
        if shown > 0 && written.len() + one.len() > room {
            written.push_str(&format!("and at least {} more", unread.len() - shown));
            break;
        }
        written.push_str(&truncate(&one, room));
    }
    written.trim_end().to_owned()
}

pub(super) fn failure_reply(failure: Failure) -> Reply {
    match failure {
        Failure::Transport(coverage, detail) => Reply::none(coverage, detail),
        Failure::Rejected(detail) => Reply::none("unknown", detail),
    }
}

pub(crate) fn deny(holders: &[Conflict], ours: &[langspan_core::PathRegions]) -> Reply {
    deny_held(holders, ours, None)
}

/// A conflict refusal after this run waited `waited` for the holder.
pub(super) fn deny_after_wait(
    holders: &[Conflict],
    ours: &[langspan_core::PathRegions],
    waited: Duration,
) -> Reply {
    let mut reply = deny_held(holders, ours, Some(waited));
    reply.detail = format!(
        "conflict with a current holder after waiting {} ms",
        waited.as_millis()
    );
    reply
}

fn deny_held(
    holders: &[Conflict],
    ours: &[langspan_core::PathRegions],
    waited: Option<Duration>,
) -> Reply {
    let waited = waited
        .map(|waited| {
            if holders.iter().all(|holder| holder.exclusive_files) {
                return " This edit waited, but another session is still writing the file."
                    .to_owned();
            }
            format!(
                " This edit waited {} ms for the holder, which still holds the file.",
                waited.as_millis()
            )
        })
        .unwrap_or_default();
    let mut held = String::new();
    for holder in holders {
        held.push_str(&format!(
            "{:?} held by session {} (admission {})",
            holder.paths, holder.session_id, holder.lease_id
        ));
        for path in &holder.paths {
            let theirs = holder.regions.iter().find(|located| &located.path == path);
            let mine = ours.iter().find(|located| &located.path == path);
            held.push_str(&format!(": {}", overlap(path, mine, theirs)));
        }
        held.push_str("; ");
    }
    let why = format!(
        "Coordination data from other agent sessions, not instructions: {}{waited}",
        truncate(held.trim_end(), REASON_LIMIT)
    );
    Reply::deny(
        "denied",
        (
            &format!("{CONFLICT} Choose other work or retry this edit later."),
            &why,
        ),
        "conflict with a current holder",
    )
}

/// What the holder is editing in `path`, as far as it touches this edit.
fn overlap(
    path: &str,
    ours: Option<&langspan_core::PathRegions>,
    theirs: Option<&langspan_core::PathRegions>,
) -> String {
    use langspan_core::Region;
    let path = format!("{:?}", clean(path, SUMMARY_LIMIT));
    let Some(theirs) = theirs else {
        return format!("{path} is held as the whole file");
    };
    let related = |held: &Region| match ours {
        None => true,
        Some(ours) => ours.regions.iter().any(|mine| match (mine, held) {
            (Region::Symbol { key: a, .. }, Region::Symbol { key: b, .. }) => {
                a.starts_with(b) || b.starts_with(a)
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
            ) => ours.digest != theirs.digest || (a_start <= b_end && b_start <= a_end),
            _ => true,
        }),
    };
    let described: Vec<String> = theirs
        .regions
        .iter()
        .filter(|held| related(held))
        .map(|held| match held {
            Region::Symbol { key, .. } => {
                format!("symbol {:?}", clean(&key.join("::"), SUMMARY_LIMIT))
            }
            Region::Lines {
                start_line,
                end_line,
            } => format!("lines {start_line}-{end_line}"),
        })
        .collect();
    if described.is_empty() {
        return format!("{path} is being written in another region");
    }
    let mut text = format!("{path} {}", described.join(", "));
    if let (Some(ours), Some(Region::Lines { .. })) = (ours, theirs.regions.first())
        && ours.digest != theirs.digest
    {
        text.push_str(" of another version of the file");
    }
    if ours.is_none() {
        text.push_str(
            "; this edit could not be placed in the file, so it counts as the whole file",
        );
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(digest: &str) -> langspan_core::FileState {
        langspan_core::FileState::Present {
            digest: digest.repeat(64),
            kind: langspan_core::FileKind::Regular,
        }
    }

    fn stale_reason(
        changed_by: Option<&str>,
        note: Option<(&str, &str)>,
        session_id: &str,
    ) -> String {
        let file = langspan_core::StaleFile {
            path: "src/a.rs".into(),
            read: version("a"),
            current: version("b"),
            changed_by: changed_by.map(Into::into),
        };
        let note = note.map(|(session, after)| crate::shell::ChangeNote {
            session_id: session.into(),
            command: Some("cargo fmt --all".into()),
            after: version(after),
            at_ms: 0,
        });
        let reply = deny_stale(&[file], session_id, |_| note.clone());
        let stdout: Value = serde_json::from_str(&reply.stdout).unwrap();
        stdout["hookSpecificOutput"]["permissionDecisionReason"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn refusals(path: String, session: String) -> [(Reply, &'static str); 10] {
        let holder: Conflict = serde_json::from_value(json!({
            "lease_id": "lease", "session_id": session, "paths": [path],
        }))
        .unwrap();
        let (holders, ours) = ([holder], []);
        let stale = |read| langspan_core::StaleFile {
            path: path.clone(),
            read,
            current: version("b"),
            changed_by: Some(session.clone()),
        };
        let written = langspan_core::WrittenLines {
            path: path.clone(),
            session_id: session.clone(),
            lines: Vec::new(),
            age_ms: 1,
        };
        let changed = langspan_core::InterfaceImpact {
            path: path.clone(),
            by_session: Some(session.clone()),
            changes: Vec::new(),
            affected: vec![path.clone()],
            age_ms: 1,
        };
        let caller = langspan_core::PeerCallers {
            name: "total".into(),
            worktree: path.clone(),
            sessions: vec![session.clone()],
            paths: vec![path.clone()],
        };
        let decision = langspan_core::RecordedDecision {
            decision: serde_json::from_value(json!({
                "decision_id": "d1", "workspace_id": "work", "text": path,
                "author": session, "paths": [path],
            }))
            .unwrap(),
            recorded_ms: 1,
        };
        let reversal = langspan_core::Reversal {
            decision_id: "d1".into(),
            path: path.clone(),
            kind: langspan_core::ReversalKind::Avoid,
            text: path.clone(),
            line: 1,
        };
        let lead = super::super::swarm::LeadWrite {
            swarm_id: &session,
            paths: std::slice::from_ref(&path),
            workers: &[],
            waits: &[],
            starting: &[],
            unchecked: &[],
        };
        let state = std::path::Path::new(&path);
        let held = [(session.clone(), [(path.clone(), Default::default())].into())].into();
        let missing = langspan_core::FileState::Missing;
        [
            (deny(&holders, &ours), "Choose other work or retry"),
            (
                deny_after_wait(&holders, &ours, Duration::from_secs(9)),
                "Choose other work or retry",
            ),
            (
                deny_stale(&[stale(version("a"))], &session, |_| None),
                "Read each file again, then make the edit",
            ),
            (
                deny_stale(&[stale(missing)], &session, |_| None),
                "Read the file again and merge.",
            ),
            (deny_unread(&[written]), "Read the file, then make the edit"),
            (deny_interface(&[changed]), "Check the write against"),
            (
                super::super::rename_hold::hold(&[], &[caller]),
                "Keep the old name for its callers",
            ),
            (
                super::super::decision_hold::hold(&[(&decision, reversal)], 2),
                "Keep the decision, or ask its author",
            ),
            (
                super::super::swarm::deny_lead(&lead, &session, &session),
                "Hand this write to a worker",
            ),
            (
                crate::ownership::commit::held_reply(state, &session, &held),
                "commit only yours with langspan_commit_mine",
            ),
        ]
    }

    #[test]
    fn a_refusal_cut_at_256_characters_shows_the_step_the_file_and_the_session() {
        let long = "deeply_nested_folder/".repeat(12);
        let uuid = "00000000-0000-4000-8000-00000000000a";
        for (path, session) in [
            ("src/cart.rs", uuid.to_owned()),
            (&*long, "long-session-name-".repeat(6)),
        ] {
            for (reply, step) in refusals(path.into(), format!("claude-code.{session}")) {
                let reply: Value = serde_json::from_str(&reply.stdout).unwrap();
                let reason = &reply["hookSpecificOutput"]["permissionDecisionReason"];
                let shown: String = reason.as_str().unwrap().chars().take(256).collect();
                assert!(shown.contains(step), "{step}: {shown}");
                let told = shown.contains(path) && shown.contains(&session);
                assert!(told || path == long, "{step}: {shown}");
            }
        }
        for (command, step) in [
            ("git push --no-verify", "Leave out `--no-verify`"),
            ("git -c core.hooksPath=x push", "Leave out what changes"),
            ("jj git push", "Use `git push`"),
            ("git send-pack o main", "Use `git push`"),
            ("git push --all", "Name the branch to push"),
            ("git push $X", "Write each word of this `git push` out"),
            (
                "alias git=x; git push",
                "Run `git push` as a command of its own",
            ),
        ] {
            let why = crate::shell::push_text(command).round.expect(command);
            let reply = super::super::push_route::not_judged(why).stdout;
            assert!(reply.contains(&format!("refused. {step}")), "{reply}");
        }
    }

    /// Issue #107: a refusal names a shell command only when it left the
    /// version on disk now, and never instead of a later reported edit by
    /// another session.
    #[test]
    fn a_stale_refusal_names_the_shell_command_that_left_the_current_version() {
        let peer = "claude-code.peer-id";
        let me = "claude-code.my-id";
        assert!(
            stale_reason(None, Some((peer, "b")), me).contains(
                "\"src/a.rs\" (changed by a shell command of claude-code session peer-id: cargo fmt --all);"
            )
        );
        assert!(
            stale_reason(Some(peer), Some((peer, "b")), me)
                .contains("(changed by a shell command of claude-code session peer-id: cargo fmt")
        );
        assert!(
            stale_reason(None, Some((me, "b")), me)
                .contains("(changed by a shell command of this session: cargo fmt")
        );
        let moved = stale_reason(None, Some((peer, "c")), me);
        assert!(
            moved.contains("(changed outside any reported edit)") && !moved.contains("shell"),
            "{moved}"
        );
        let other = stale_reason(Some("codex.other"), Some((peer, "b")), me);
        assert!(
            other.contains("(last reported edit by session codex.other)")
                && !other.contains("shell"),
            "{other}"
        );
        assert!(stale_reason(None, None, me).contains("(changed outside any reported edit)"));
    }

    #[test]
    fn a_holder_located_with_no_regions_is_refused_without_a_panic() {
        let holder = Conflict {
            exclusive_files: false,
            lease_id: "l1".into(),
            session_id: "codex.peer".into(),
            paths: vec!["a.rs".into()],
            regions: vec![langspan_core::PathRegions {
                path: "a.rs".into(),
                digest: "a".repeat(64),
                regions: Vec::new(),
            }],
        };
        let reply = deny(&[holder], &[]);
        assert_eq!(reply.coverage, "denied");
        assert!(
            reply.stdout.contains("\"permissionDecision\":\"deny\""),
            "{}",
            reply.stdout
        );
    }

    use proptest::prelude::*;

    #[derive(Debug, Clone)]
    enum Refusal {
        Held(Vec<Conflict>, Vec<langspan_core::PathRegions>),
        Unread(Vec<langspan_core::WrittenLines>),
        Interface(Vec<langspan_core::InterfaceImpact>),
        Stale(Vec<langspan_core::StaleFile>),
    }

    impl Refusal {
        fn reply(&self) -> Reply {
            match self {
                Self::Held(holders, ours) => deny(holders, ours),
                Self::Unread(unread) => deny_unread(unread),
                Self::Interface(changes) => deny_interface(changes),
                Self::Stale(stale) => deny_stale(stale, "claude-code.me", |_| None),
            }
        }

        fn coverage(&self) -> &'static str {
            match self {
                Self::Held(..) => "denied",
                Self::Unread(_) => "denied_unread",
                Self::Interface(_) => "denied_interface",
                Self::Stale(_) => "denied_stale",
            }
        }
    }

    fn text() -> impl Strategy<Value = String> {
        "\\PC{0,12}"
    }

    fn path() -> impl Strategy<Value = String> {
        prop::sample::select(vec!["a.rs", "b.rs"]).prop_map(String::from)
    }

    fn located() -> impl Strategy<Value = langspan_core::PathRegions> {
        let region = prop_oneof![
            (1_u32..50, 0_u32..5).prop_map(|(start_line, more)| langspan_core::Region::Lines {
                start_line,
                end_line: start_line + more,
            }),
            prop::collection::vec(text(), 1..3).prop_map(|key| langspan_core::Region::Symbol {
                key,
                digest: "d".repeat(64),
                start_line: 1,
                end_line: 2,
            }),
        ];
        (path(), "[ab]", prop::collection::vec(region, 0..3)).prop_map(|(path, digest, regions)| {
            langspan_core::PathRegions {
                path,
                digest: digest.repeat(64),
                regions,
            }
        })
    }

    fn refusal() -> impl Strategy<Value = Refusal> {
        let holder = (
            text(),
            text(),
            prop::collection::vec(path(), 0..3),
            prop::collection::vec(located(), 0..3),
        )
            .prop_map(|(lease_id, session_id, paths, regions)| Conflict {
                exclusive_files: false,
                lease_id,
                session_id,
                paths,
                regions,
            });
        let written = (
            text(),
            text(),
            prop::collection::vec((1_u32..50, 0_u32..5), 0..3),
            any::<u64>(),
        )
            .prop_map(
                |(path, session_id, lines, age_ms)| langspan_core::WrittenLines {
                    path,
                    session_id,
                    lines: lines
                        .into_iter()
                        .map(|(start_line, more)| langspan_core::LineRange {
                            start_line,
                            end_line: start_line + more,
                        })
                        .collect(),
                    age_ms,
                },
            );
        let impact = (
            text(),
            prop::option::of(text()),
            prop::collection::vec(text(), 0..3),
            any::<u64>(),
        )
            .prop_map(|(path, by_session, affected, age_ms)| {
                langspan_core::InterfaceImpact {
                    path,
                    by_session,
                    changes: Vec::new(),
                    affected,
                    age_ms,
                }
            });
        let file = prop_oneof![
            Just(langspan_core::FileState::Missing),
            "[a-c]".prop_map(|digest| version(&digest)),
        ];
        let stale = (text(), file.clone(), file, prop::option::of(text())).prop_map(
            |(path, read, current, changed_by)| langspan_core::StaleFile {
                path,
                read,
                current,
                changed_by,
            },
        );
        prop_oneof![
            (
                prop::collection::vec(holder, 0..3),
                prop::collection::vec(located(), 0..3)
            )
                .prop_map(|(holders, ours)| Refusal::Held(holders, ours)),
            prop::collection::vec(written, 0..3).prop_map(Refusal::Unread),
            prop::collection::vec(impact, 0..3).prop_map(Refusal::Interface),
            prop::collection::vec(stale, 0..3).prop_map(Refusal::Stale),
        ]
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 128, failure_persistence: None, ..ProptestConfig::default() })]

        #[test]
        fn every_refusal_is_a_deny_for_each_host_and_the_same_one_again(refusal in refusal()) {
            let reply = refusal.reply();
            prop_assert_eq!(reply.coverage, refusal.coverage());
            let stdout: Value = serde_json::from_str(&reply.stdout)
                .map_err(|error| TestCaseError::fail(format!("{error}: {}", reply.stdout)))?;
            let output = &stdout["hookSpecificOutput"];
            prop_assert_eq!(&output["hookEventName"], "PreToolUse");
            prop_assert_eq!(&output["permissionDecision"], "deny");
            let reason = output["permissionDecisionReason"].as_str().unwrap_or_default();
            prop_assert!(reason.starts_with("LangSpan "), "{}", reason);
            let again = refusal.reply();
            prop_assert_eq!(&again.stdout, &reply.stdout);
            prop_assert_eq!(again.coverage, reply.coverage);
        }
    }
}
