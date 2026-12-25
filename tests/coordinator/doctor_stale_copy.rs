#![cfg(unix)]
//! End-to-end tests for `langspan doctor` on
//! working copies that lack lines `HEAD` gained, with no live session owning
//! the edit (issue #899).

use crate::support;

use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output, Stdio},
};

struct Harness {
    base: PathBuf,
    home: PathBuf,
    state: PathBuf,
    repo: PathBuf,
    daemon: Option<support::Owned>,
}

impl Harness {
    fn new(name: &str) -> Self {
        let base = support::scratch_dir(&format!("ls-d899-{name}"));
        let home = base.join("home");
        let state = base.join("state");
        let repo = base.join("repo");
        fs::create_dir_all(&home).unwrap();
        support::private_dir(&state);
        fs::create_dir_all(&repo).unwrap();

        support::git(&repo, &["init", "-b", "main"]);
        fs::write(repo.join("a.rs"), "fn base_a() {}\nfn keep_a() {}\n").unwrap();
        fs::write(repo.join("b.rs"), "fn base_b() {}\nfn keep_b() {}\n").unwrap();
        fs::write(repo.join("c.rs"), "fn base_c() {}\nfn keep_c() {}\n").unwrap();
        support::git(&repo, &["add", "."]);
        support::git(&repo, &["commit", "-m", "initial"]);

        let mut daemon_cmd = Command::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut daemon_cmd, &home)
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["daemon", "--state-dir"])
            .arg(support::socket_fits(&state))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());
        let mut daemon = support::Owned::spawn(&mut daemon_cmd);
        support::daemon_started(&state, &mut daemon);

        let harness = Self {
            base,
            home,
            state,
            repo,
            daemon: Some(daemon),
        };
        let added = harness.cli(&[
            "workspace",
            "add",
            "w1",
            harness.repo.to_str().unwrap(),
            "--request-id",
            "ws-add",
        ]);
        assert!(added.status.success(), "{added:?}");
        harness
    }

    fn cli(&self, args: &[&str]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut command, &self.home)
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(&self.state)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command.output().expect("run langspan")
    }

    fn send_hook(&self, event: &str, payload: &Value) {
        let mut full = payload.clone();
        full["hook_event_name"] = json!(event);
        let output = support::hook_call(
            &self.state,
            "claude-code",
            "w1",
            &self.repo,
            &["--budget-ms", "4000"],
            &full,
        );
        assert!(
            output.status.success(),
            "hook {event} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    /// Record a real read + edit write through Claude Code hooks so both the
    /// coordinator and the local line journal record `session`'s edit of `rel`.
    fn session_edit(&self, session: &str, tool_id: &str, rel: &str, new_content: &str) {
        let file = self.repo.join(rel);
        let file_str = file.to_str().unwrap();
        self.send_hook(
            "PostToolUse",
            &json!({
                "session_id": session,
                "cwd": self.repo,
                "tool_name": "Read",
                "tool_use_id": format!("{tool_id}-read"),
                "tool_input": {"file_path": file_str}
            }),
        );
        self.send_hook(
            "PreToolUse",
            &json!({
                "session_id": session,
                "cwd": self.repo,
                "tool_name": "Edit",
                "tool_use_id": tool_id,
                "tool_input": {"file_path": file_str, "old_string": "a", "new_string": "b"}
            }),
        );
        fs::write(&file, new_content).unwrap();
        self.send_hook(
            "PostToolUse",
            &json!({
                "session_id": session,
                "cwd": self.repo,
                "tool_name": "Edit",
                "tool_use_id": tool_id,
                "tool_input": {"file_path": file_str, "old_string": "a", "new_string": "b"}
            }),
        );
    }

    fn end_session(&self, session: &str) {
        self.send_hook(
            "SessionEnd",
            &json!({
                "session_id": session,
                "cwd": self.repo
            }),
        );
    }

    fn doctor_json(&self) -> Value {
        let out = self.cli(&["doctor", "--root", self.repo.to_str().unwrap(), "--json"]);
        serde_json::from_slice(&out.stdout).expect("doctor json")
    }

    /// What `doctor --root ROOT` says of working copies that lack lines.
    fn stale(&self, root: &std::path::Path) -> Vec<String> {
        let out = self.cli(&["doctor", "--root", root.to_str().unwrap(), "--json"]);
        let report: Value = serde_json::from_slice(&out.stdout).expect("doctor json");
        let findings = report["findings"].as_array().unwrap().iter();
        findings
            .filter_map(|finding| finding["detail"].as_str())
            .filter(|detail| detail.contains("lacks"))
            .map(str::to_owned)
            .collect()
    }

    /// Commit a line more in each file, then leave each without it.
    fn head_gains_a_line_the_copies_lack(&self, paths: &[&str]) {
        for path in paths {
            fs::write(self.repo.join(path), "fn old() {}\nfn gained() {}\n").unwrap();
        }
        support::git(&self.repo, &["add", "."]);
        support::git(&self.repo, &["commit", "-m", "gain a line"]);
        for path in paths {
            fs::write(self.repo.join(path), "fn old() {}\nfn left() {}\n").unwrap();
        }
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

#[test]
fn doctor_flags_an_ended_sessions_stale_copy_and_its_command_saves_the_leftover_first() {
    let h = Harness::new("ended");
    let leftover = "fn base_a() {}\nfn keep_a() {}\nfn leftover_from_ended() {}\n";
    h.session_edit("s-ended", "edit-a-1", "a.rs", leftover);
    h.end_session("s-ended");

    let head_a =
        "fn base_a() {}\nfn keep_a() {}\nfn gained_by_head_one() {}\nfn gained_by_head_two() {}\n";
    fs::write(h.repo.join("a.rs"), head_a).unwrap();
    support::git(&h.repo, &["add", "a.rs"]);
    support::git(&h.repo, &["commit", "-m", "head gains lines in a.rs"]);
    let staged = format!("{head_a}fn staged_only() {{}}\n");
    fs::write(h.repo.join("a.rs"), &staged).unwrap();
    support::git(&h.repo, &["add", "a.rs"]);
    fs::write(h.repo.join("a.rs"), leftover).unwrap();

    fs::write(
        h.repo.join("b.rs"),
        "fn base_b() {}\nfn keep_b() {}\nfn benign_addition() {}\n",
    )
    .unwrap();

    let report = h.doctor_json();
    let findings = report["findings"].as_array().unwrap();
    let stale: Vec<&Value> = findings
        .iter()
        .filter(|f| f["detail"].as_str().is_some_and(|d| d.contains("lacks")))
        .collect();
    assert_eq!(stale.len(), 1, "expected only a.rs flagged: {findings:?}");
    let detail = stale[0]["detail"].as_str().unwrap();
    assert_eq!(stale[0]["ok"], json!(false));
    assert!(detail.contains("a.rs"), "{detail}");
    assert!(detail.contains("claude-code.s-ended"), "{detail}");
    assert!(detail.contains("ended"), "{detail}");
    run_named(detail, 0);
    assert_eq!(fs::read_to_string(h.repo.join("a.rs")).unwrap(), head_a);
    let saved = support::git(&h.repo, &["show", "stash@{0}:a.rs"]);
    assert_eq!(saved, leftover, "the leftover edit is kept");
    let index = support::git(&h.repo, &["show", "stash@{0}^2:a.rs"]);
    assert_eq!(index, staged, "and so is what was staged");
    run_named(detail, 1);
    assert_eq!(fs::read_to_string(h.repo.join("a.rs")).unwrap(), leftover);
    support::git(&h.repo, &["checkout", "HEAD", "--", "a.rs"]);
    let benign = fs::read_to_string(h.repo.join("b.rs")).unwrap();
    assert!(benign.contains("benign_addition"), "b.rs was not named");

    let after = h.doctor_json();
    let remaining: Vec<&Value> = after["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["detail"].as_str().is_some_and(|d| d.contains("lacks")))
        .collect();
    assert!(
        remaining.is_empty(),
        "a.rs should be clean now: {remaining:?}"
    );
}

#[test]
fn doctor_respects_live_owner_and_flags_live_writer_when_sync_moves_head() {
    let h = Harness::new("live");
    support::git(&h.repo, &["checkout", "-b", "upstream"]);
    let head_b = "fn base_b() {}\nfn keep_b() {}\nfn upstream_b_line() {}\n";
    let head_c = "fn base_c() {}\nfn keep_c() {}\nfn upstream_c_line() {}\n";
    fs::write(h.repo.join("b.rs"), head_b).unwrap();
    fs::write(h.repo.join("c.rs"), head_c).unwrap();
    support::git(&h.repo, &["add", "b.rs", "c.rs"]);
    support::git(&h.repo, &["commit", "-m", "upstream additions"]);

    support::git(&h.repo, &["checkout", "main"]);
    fs::write(h.repo.join("main_only.rs"), "fn main_only() {}\n").unwrap();
    support::git(&h.repo, &["add", "main_only.rs"]);
    support::git(&h.repo, &["commit", "-m", "main commit"]);

    let stale_c = "fn base_c() {}\nfn keep_c() {}\nfn live_c_work() {}\n";
    h.session_edit("s-live-c", "edit-c-1", "c.rs", stale_c);
    support::git(&h.repo, &["checkout", "HEAD", "--", "c.rs"]);
    support::git(
        &h.repo,
        &["merge", "--no-ff", "upstream", "-m", "sync upstream"],
    );
    fs::write(h.repo.join("c.rs"), stale_c).unwrap();

    h.session_edit(
        "s-live-b",
        "edit-b-1",
        "b.rs",
        "fn base_b() {}\nfn keep_b() {}\n",
    );

    let report = h.doctor_json();
    let stale: Vec<String> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["detail"].as_str())
        .filter(|d| d.contains("lacks"))
        .map(str::to_owned)
        .collect();
    assert_eq!(
        stale.len(),
        1,
        "only c.rs should be flagged (not b.rs): {stale:?}"
    );
    assert!(stale[0].contains("c.rs"), "{}", stale[0]);
    assert!(stale[0].contains("claude-code.s-live-c"), "{}", stale[0]);
    assert!(stale[0].contains("still live"), "{}", stale[0]);
    assert!(
        stale[0].contains("Ask session claude-code.s-live-c first"),
        "{}",
        stale[0]
    );
}

/// Run the Git command `detail` names at `index`, as a person would paste it.
fn run_named(detail: &str, index: usize) {
    let command = detail.split('`').nth(2 * index + 1).expect("a command");
    let ran = Command::new("sh").args(["-c", command]).output().unwrap();
    assert!(ran.status.success(), "{command}: {ran:?}");
}

#[test]
fn the_named_command_takes_only_the_named_file() {
    let h = Harness::new("names");
    fs::create_dir(h.repo.join("sub")).unwrap();
    let paths = ["a.rs", "[ab].rs", "sub/a.rs"];
    for path in paths {
        fs::write(h.repo.join(path), "fn old() {}\n").unwrap();
    }
    support::git(&h.repo, &["add", "."]);
    support::git(&h.repo, &["commit", "-m", "three files"]);
    h.head_gains_a_line_the_copies_lack(&paths);
    let changed = || support::git(&h.repo, &["diff", "--name-only", "HEAD"]);

    let of = |details: Vec<String>, path: &str| {
        let named = format!("working copy of {path} lacks");
        let found = details.into_iter().find(|detail| detail.contains(&named));
        found.unwrap_or_else(|| panic!("{path} was not named"))
    };
    run_named(&of(h.stale(&h.repo), "[ab].rs"), 0);
    assert_eq!(changed(), "a.rs\nsub/a.rs\n");
    run_named(&of(h.stale(&h.repo.join("sub")), "a.rs"), 0);
    assert_eq!(changed(), "sub/a.rs\n");
}

#[test]
fn doctor_says_to_ask_every_live_session_with_work_in_the_file() {
    let h = Harness::new("ask");
    h.session_edit("s-live", "live-1", "a.rs", "fn old() {}\nfn live() {}\n");
    h.session_edit("s-late", "late-1", "a.rs", "fn old() {}\nfn late() {}\n");
    h.session_edit("s-holds", "holds-1", "c.rs", "fn keep_c() {}\n");
    h.end_session("s-late");
    h.head_gains_a_line_the_copies_lack(&["a.rs", "b.rs"]);
    let holds = ["admit", "claude-code.s-holds", "b.rs", "--ttl-ms", "60000"];
    let held = h.cli(&[&holds[..], &["--request-id", "hold-b"]].concat());
    assert!(held.status.success(), "{held:?}");

    let stale = h.stale(&h.repo);
    let ask = |path: &str, session: &str| {
        let said = format!("Ask session claude-code.{session} first, then run");
        let named = format!("working copy of {path} lacks");
        let told = (stale.iter()).any(|d| d.contains(&named) && d.contains(&said));
        assert!(told, "{path}: {stale:?}");
    };
    ask("a.rs", "s-live");
    ask("b.rs", "s-holds");
}

#[test]
fn doctor_says_to_ask_first_while_it_cannot_tell_who_is_live() {
    let mut h = Harness::new("unreachable");
    h.head_gains_a_line_the_copies_lack(&["a.rs"]);
    h.daemon = None;
    let stale = h.stale(&h.repo);
    assert_eq!(stale.len(), 1, "{stale:?}");
    let said = "Ask any agent working here first, then run";
    assert!(stale[0].contains(said), "{}", stale[0]);
}
