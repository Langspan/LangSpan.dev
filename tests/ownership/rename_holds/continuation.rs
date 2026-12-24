use super::*;

const FILE: &str = "src/config.rs";

fn with_warning(check: impl FnOnce(&Fixture, &str, HookRun)) {
    with_indexed_caller("src/main.rs", CALLER, |w| {
        let text = CONFIG.replace("parse_config", "load_config");
        let held = w.write("app", "first", "original", FILE, &text);
        assert_eq!(held.coverage, "held_rename", "{}", held.detail);
        check(w, &text, held);
    });
}

#[test]
fn a_new_session_records_which_warning_it_continues() {
    with_warning(|w, text, _| {
        let resumed = w.write("app", "resumed", "repeat", FILE, text);
        assert_eq!(resumed.coverage, "admitted", "{}", resumed.detail);
        let ids = langspan::hook::identities_for("claude-code", "first", "original");
        let warning = langspan::hook::wire_id("rename-held", &["claude-code", &ids.operation_id]);
        assert!(resumed.detail.contains(&warning), "{}", resumed.detail);
    });
}

#[test]
fn a_different_workspace_at_the_same_root_needs_a_fresh_decision() {
    with_live_caller("src/main.rs", CALLER, |w| {
        let text = CONFIG.replace("parse_config", "load_config");
        let held = w.write("app", "first", "original", FILE, &text);
        assert_eq!(held.coverage, "held_rename", "{}", held.detail);
        let continued = w.write("app", "resumed", "repeat", FILE, &text);
        assert_eq!(continued.coverage, "admitted", "{}", continued.detail);
        w.failed("app", "resumed", "repeat", FILE, &text);
        let root = w.root("app");
        let state = w.base.join("state");
        support::owner_grants(&state, true);
        let removed = w.cli(&[
            "workspace",
            "remove",
            "app",
            "--apply",
            "--request-id",
            "drop-app",
        ]);
        assert_eq!(removed.0, 0, "{}", removed.1);
        let added = w.cli(&[
            "workspace",
            "add",
            "alias",
            root.to_str().unwrap(),
            "--request-id",
            "add-alias",
        ]);
        assert_eq!(added.0, 0, "{}", added.1);
        support::owner_grants(&state, false);
        let mut attempt = 0;
        support::wait_for("another workspace id at the same root", WAIT, || {
            attempt += 1;
            let session = format!("alias-{attempt}");
            let call = format!("alias-{attempt}");
            let run = w.write_in("alias", &root, &session, &call, FILE, &text);
            if run.coverage == "held_rename" {
                assert!(run.reason().contains("src/main.rs"), "{}", run.reason());
                return Ok(());
            }
            if run.coverage == "admitted" {
                w.failed_in("alias", &root, &session, &call, FILE, &text);
                return Err(run.detail);
            }
            Err(format!("{} {}", run.coverage, run.detail))
        });
    });
}

#[test]
fn a_new_outside_caller_between_runs_holds_again() {
    with_live_caller("src/main.rs", CALLER, |w| {
        let text = CONFIG.replace("parse_config", "load_config");
        let held = w.write("app", "first", "original", FILE, &text);
        assert_eq!(held.coverage, "held_rename", "{}", held.detail);
        let continued = w.write("app", "resumed", "repeat", FILE, &text);
        assert_eq!(continued.coverage, "admitted", "{}", continued.detail);
        w.failed("app", "resumed", "repeat", FILE, &text);
        let extra = w.root("tree").join("src/extra.rs");
        fs::write(
            &extra,
            "fn later() {\n    let _ = config::parse_config(\"z\");\n}\n",
        )
        .unwrap();
        let mut attempt = 0;
        support::wait_for("a new outside caller to hold the rename", WAIT, || {
            attempt += 1;
            let session = format!("later-{attempt}");
            let call = format!("later-{attempt}");
            let run = w.write("app", &session, &call, FILE, &text);
            if run.coverage == "held_rename" && run.reason().contains("extra.rs") {
                return Ok(());
            }
            if run.coverage == "admitted" || run.coverage == "held_rename" {
                if run.coverage == "admitted" {
                    w.failed("app", &session, &call, FILE, &text);
                }
                return Err(run.detail);
            }
            Err(format!("{} {}", run.coverage, run.detail))
        });
    });
}

#[test]
fn changed_inputs_require_their_own_warning() {
    with_warning(|w, text, _| {
        let proposal = format!("{text}\n");
        let changed = w.write("app", "changed", "propose", FILE, &proposal);
        assert_eq!(changed.coverage, "held_rename", "{}", changed.detail);
        fs::write(w.root("app").join(FILE), format!("{CONFIG}\n")).unwrap();
        let target = w.write("app", "target", "propose", FILE, &proposal);
        assert_eq!(target.coverage, "held_rename", "{}", target.detail);
        fs::write(w.root("tree").join("src/main.rs"), format!("{CALLER}\n\n")).unwrap();
        let caller = w.write("app", "caller", "propose", FILE, &proposal);
        assert_eq!(caller.coverage, "held_rename", "{}", caller.detail);
        let resumed = w.write("app", "resumed", "repeat", FILE, &proposal);
        assert_eq!(resumed.coverage, "admitted", "{}", resumed.detail);
        w.failed("app", "resumed", "repeat", FILE, &proposal);
        let other = w.root("second");
        let path = other.to_str().unwrap();
        git(
            &w.root("app"),
            &["worktree", "add", "--quiet", "--detach", path],
        );
        let registered = w.cli(&[
            "workspace",
            "add",
            "second",
            path,
            "--request-id",
            "ws-second",
        ]);
        assert_eq!(registered.0, 0, "{}", registered.1);
        fs::write(other.join(FILE), format!("{CONFIG}\n")).unwrap();
        let workspace = w.write("second", "elsewhere", "repeat", FILE, &proposal);
        assert_eq!(workspace.coverage, "held_rename", "{}", workspace.detail);
    });
}

#[test]
fn original_delivery_replays_even_after_the_caller_disappears() {
    with_warning(|w, text, first| {
        fs::remove_file(w.root("tree").join("src/main.rs")).unwrap();
        let replay = w.write("app", "first", "original", FILE, text);
        assert_eq!(replay.coverage, "held_rename", "{}", replay.detail);
        assert_eq!(replay.stdout, first.stdout);
    });
}

#[test]
fn continuation_still_needs_current_source_and_an_available_file() {
    with_warning(|w, text, _| {
        let root = w.root("app");
        let path = root.join(FILE);
        fs::write(&path, format!("{CONFIG}\n")).unwrap();
        let read = w.hook_in(
            "claude-code",
            "app",
            &w.root("app"),
            json!({
                "session_id": "stale", "cwd": root, "hook_event_name": "PostToolUse",
                "tool_name": "Read", "tool_use_id": "read", "tool_input": {"file_path": path}
            }),
        );
        assert_eq!(read.coverage, "read_recorded", "{}", read.detail);
        fs::write(path, CONFIG).unwrap();
        let stale = w.claude("app", "stale", "repeat", FILE, text, "PreToolUse");
        assert_eq!(stale.coverage, "denied_stale", "{}", stale.detail);
        let unread = w.claude("app", "unread", "repeat", FILE, text, "PreToolUse");
        assert_eq!(unread.coverage, "denied_stale", "{}", unread.detail);
        let holder = w.write("app", "holder", "hold", FILE, CONFIG);
        assert_eq!(holder.coverage, "admitted", "{}", holder.detail);
        let conflict = w.write("app", "resumed", "repeat", FILE, text);
        assert_eq!(conflict.coverage, "denied", "{}", conflict.detail);
        assert!(conflict.reason().contains("holder"));
    });
}

#[test]
fn same_session_can_repeat_and_the_original_stays_held() {
    with_warning(|w, text, held| {
        let repeated = w.write("app", "first", "repeat", FILE, text);
        assert_eq!(repeated.coverage, "admitted", "{}", repeated.detail);
        w.failed("app", "first", "repeat", FILE, text);
        fs::write(w.root("app").join(FILE), text).unwrap();
        let replay = w.claude("app", "first", "original", FILE, text, "PreToolUse");
        assert_eq!(replay.coverage, "held_rename", "{}", replay.detail);
        assert_eq!(replay.stdout, held.stdout);
    });
}

#[test]
fn the_warning_and_dated_decision_cover_one_shot_agents() {
    with_warning(|_, _, held| {
        assert!(held.reason().contains("new run"), "{}", held.reason());
        let adr = include_str!("../../../docs/adr/0042-semantic-layer.md");
        assert!(adr.contains("6 December 2026") && adr.contains("1338"));
    });
}

#[test]
fn a_codex_patch_binds_the_original_contents_of_its_other_target() {
    const PATCH: &str = "*** Begin Patch\n*** Update File: src/config.rs\n@@\n-pub fn parse_config(text: &str) -> u32 {\n+pub fn load_config(text: &str) -> u32 {\n*** Update File: notes.txt\n@@\n-old\n+new\n*** End Patch";
    with_indexed_caller("src/main.rs", CALLER, |w| {
        let other = w.root("app").join("notes.txt");
        fs::write(&other, "old\n").unwrap();
        let held = w.codex_patch("one", "patch", PATCH);
        assert_eq!(held.coverage, "held_rename", "{}", held.detail);
        fs::write(other, "old\nmore\n").unwrap();
        let changed = w.codex_patch("two", "patch", PATCH);
        assert_eq!(changed.coverage, "held_rename", "{}", changed.detail);
        let resumed = w.codex_patch("three", "patch", PATCH);
        assert_eq!(resumed.coverage, "admitted", "{}", resumed.detail);
    });
}

#[test]
fn continuation_checks_line_ownership() {
    with_indexed_caller("src/main.rs", CALLER, |w| {
        let current = CONFIG.replace("text: &str", "text: &str, value: u32");
        let owner = w.write("app", "owner", "edit", FILE, &current);
        assert_eq!(owner.coverage, "admitted", "{}", owner.detail);
        fs::write(w.root("app").join(FILE), &current).unwrap();
        w.claude("app", "owner", "edit", FILE, &current, "PostToolUse");
        let patch = "*** Begin Patch\n*** Update File: src/config.rs\n@@\n-pub fn parse_config(text: &str, value: u32) -> u32 {\n+pub fn load_config(text: &str, value: u32) -> u32 {\n*** End Patch";
        let held = w.codex_patch("first", "one", patch);
        assert_eq!(held.coverage, "held_rename", "{}", held.detail);
        let resumed = w.codex_patch("resumed", "two", patch);
        assert_eq!(resumed.coverage, "denied_unread", "{}", resumed.detail);
    });
}

#[test]
fn repositories_on_one_daemon_each_require_a_warning() {
    let w = Fixture::new();
    let other = w.root("other");
    let path = other.to_str().unwrap();
    git(&w.root("app"), &["clone", "--quiet", ".", path]);
    let peer = w.root("peer");
    git(
        &other,
        &[
            "worktree",
            "add",
            "--quiet",
            "--detach",
            peer.to_str().unwrap(),
        ],
    );
    for (name, root) in [("other", &other), ("peer", &peer)] {
        let registered = w.cli(&[
            "workspace",
            "add",
            name,
            root.to_str().unwrap(),
            "--request-id",
            name,
        ]);
        assert_eq!(registered.0, 0, "{}", registered.1);
    }
    let text = CONFIG.replace("parse_config", "load_config");
    for (workspace, caller) in [("app", "tree"), ("other", "peer")] {
        fs::write(w.root(caller).join("src/main.rs"), CALLER).unwrap();
        let probe = format!("{text}\n");
        let index_session = format!("{workspace}-index");
        let mut attempt = 0;
        support::wait_for("the repository's own uncommitted caller", WAIT, || {
            attempt += 1;
            let call = format!("{workspace}-{attempt}");
            let run = w.write(workspace, &index_session, &call, FILE, &probe);
            if run.coverage == "held_rename" {
                assert!(run.reason().contains(w.root(caller).to_str().unwrap()));
                return Ok(());
            }
            assert_eq!(run.coverage, "admitted", "{}", run.detail);
            w.failed(workspace, &index_session, &call, FILE, &probe);
            Err(run.detail)
        });
        let held = w.write(workspace, workspace, "original", FILE, &text);
        assert_eq!(held.coverage, "held_rename", "{}", held.detail);
    }
    let resumed = w.write("other", "resumed", "repeat", FILE, &text);
    assert_eq!(resumed.coverage, "admitted", "{}", resumed.detail);
}

#[test]
fn the_continuation_record_names_its_warning_and_expiry_preserves_replay() {
    with_warning(|w, text, original| {
        let marks = w.base.join("state/rename-continuations");
        let resumed = w.write("app", "resumed", "repeat", FILE, text);
        assert_eq!(resumed.coverage, "admitted", "{}", resumed.detail);
        w.failed("app", "resumed", "repeat", FILE, text);
        let ids = langspan::hook::identities_for("claude-code", "resumed", "repeat");
        let record: Value =
            serde_json::from_slice(&fs::read(marks.join(ids.operation_id)).unwrap()).unwrap();
        let first = langspan::hook::identities_for("claude-code", "first", "original");
        let warning = langspan::hook::wire_id("rename-held", &["claude-code", &first.operation_id]);
        assert_eq!(record["request_id"], warning);
        let slots: Vec<_> = fs::read_dir(&marks)
            .unwrap()
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("lsh1-rename-targets-")
            })
            .collect();
        let [slot] = slots.as_slice() else {
            panic!("expected one target set")
        };
        let mut expired = record;
        expired["recorded_ms"] = json!(0);
        fs::write(slot.path(), serde_json::to_vec(&expired).unwrap()).unwrap();
        let fresh = w.write("app", "late", "repeat", FILE, text);
        assert_eq!(fresh.coverage, "held_rename", "{}", fresh.detail);
        let replay = w.write("app", "first", "original", FILE, text);
        assert_eq!(replay.stdout, original.stdout);
    });
}
