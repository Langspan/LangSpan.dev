use super::*;

#[test]
fn a_second_ref_move_tells_the_agent_to_retry_in_plain_text() {
    let f = Fixture::new();
    f.claude_edits(ALICE, "edit", "a.txt", "alpha", "Alice");
    f.hooks(&[(
        "pre-commit",
        r#"next=$(git commit-tree 'HEAD^{tree}' -p HEAD -m peer)
git update-ref HEAD "$next" HEAD"#,
    )]);
    let out = f.commit_mine(ALICE, "Alice");
    assert_eq!(out.status.code(), Some(1));
    let error = String::from_utf8(out.stderr).unwrap();
    assert!(
        error.starts_with("langspan commit --mine: HEAD moved twice"),
        "{error}"
    );
    assert!(error.contains("commit --mine"), "{error}");
    assert_eq!(f.subjects(), "peer\npeer\nstart\n");
}

#[test]
fn a_landing_error_keeps_the_recovery_in_plain_text_unless_json_is_requested() {
    let f = Fixture::new();
    for json in [false, true] {
        let mut cmd = Process::new(env!("CARGO_BIN_EXE_langspan"));
        cmd.current_dir(f.work())
            .arg("--state-dir")
            .arg(f.state_dir())
            .args(["land"]);
        if json {
            cmd.arg("--json");
        }
        let out = cmd.output().unwrap();
        assert_eq!(out.status.code(), Some(1));
        let error = String::from_utf8(out.stderr).unwrap();
        if json {
            let record: Value = serde_json::from_str(&error).unwrap();
            assert_eq!(record["level"], "error");
            assert!(
                record["message"]
                    .as_str()
                    .unwrap()
                    .contains("name the commits"),
                "{record}"
            );
        } else {
            assert!(error.starts_with("langspan land: "), "{error}");
            assert!(error.contains("name the commits"), "{error}");
        }
    }
}

fn paused_commit(f: &Fixture, session: &str, name: &str) -> (Child, fs::File) {
    use std::io::BufRead;
    let fifo = f.base.join(name);
    assert!(
        Process::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    let resume = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&fifo)
        .unwrap();
    let mut child = f
        .commit_command(session, name)
        .env("READY_FIFO", &fifo)
        .stderr(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut diagnostics = std::io::BufReader::new(child.stderr.take().unwrap());
    let mut line = String::new();
    while !line.ends_with("ready\n") {
        assert_ne!(diagnostics.read_line(&mut line).unwrap(), 0, "{line}");
    }
    child.stderr = Some(diagnostics.into_inner());
    (child, resume)
}

#[test]
fn a_moved_head_retires_the_peer_claim_for_an_identical_adjacent_line() {
    let f = Fixture::new();
    f.hooks(&[(
        "pre-commit",
        r#"if mkdir "$READY_FIFO.once" 2>/dev/null; then
echo ready >&2
read -r resume < "$READY_FIFO"
fi"#,
    )]);
    f.claude_edits(
        BOB,
        "bob-1",
        "shared.txt",
        "line 8\n",
        "line 8\nBob\nsame\n",
    );
    let bob_text = f.read("shared.txt");
    let (bob, mut release_bob) = paused_commit(&f, BOB, "Bob");
    f.reread_and_edit(ALICE, "alice-1", "shared.txt", "same\n", "same\nsame\n");
    f.claude_edits(ALICE, "alice-2", "a.txt", "alpha", "Alice");
    let (alice, mut release_alice) = paused_commit(&f, ALICE, "Alice");
    writeln!(release_bob, "resume").unwrap();
    let bob = bob.wait_with_output().unwrap();
    writeln!(release_alice, "resume").unwrap();
    let alice = alice.wait_with_output().unwrap();
    assert!(bob.status.success(), "{}", said(&bob));
    assert!(alice.status.success(), "{}", said(&alice));
    assert_eq!(f.subjects(), "Alice\nBob\nstart\n");
    assert_eq!(git(&f.work(), &["show", "HEAD^:shared.txt"]), bob_text);
    assert_eq!(git(&f.work(), &["show", "HEAD^:a.txt"]), "alpha\n");
    assert_eq!(
        git(&f.work(), &["show", "HEAD:shared.txt"]),
        bob_text.replace("same\n", "same\nsame\n")
    );
    assert_eq!(git(&f.work(), &["show", "HEAD:a.txt"]), "Alice\n");
    assert_eq!(f.status(), "");
}

#[test]
fn retry_after_an_adjacent_peer_commit_keeps_each_writers_lines() {
    let f = Fixture::new();
    f.claude_edits(ALICE, "alice-edit", "shared.txt", "line 8\n", "Alice\n");
    f.claude_edits(BOB, "bob-edit", "shared.txt", "line 9\n", "Bob\n");
    let peer = format!(
        "{MOVE_HEAD_ONCE}{} --session claude-code.{BOB}",
        f.commit_mine_command("Bob")
    );
    f.hooks(&[("pre-commit", &peer)]);
    let output = f.commit_mine(ALICE, "Alice");
    assert!(output.status.success(), "{}", said(&output));
    assert_eq!(f.subjects(), "Alice\nBob\nstart\n");
    let bob = numbered().replace("line 9\n", "Bob\n");
    assert_eq!(git(&f.work(), &["show", "HEAD^:shared.txt"]), bob);
    assert_eq!(
        git(&f.work(), &["show", "HEAD:shared.txt"]),
        bob.replace("line 8\n", "Alice\n")
    );
    assert_eq!(f.status(), "");
}

const PRIVATE: &str = r#"test "$GIT_EDITOR" = :
test "$GIT_INDEX_FILE" != "$(pwd)/.git/index"
test "$(git show :a.txt)" = 'alpha, by Alice'
test "$(git show :b.txt)" = beta
printf '%s\n' "$GIT_INDEX_FILE" > .git/hook-index"#;

fn staged_peer() -> Fixture {
    let f = Fixture::new();
    f.claude_edits(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    fs::write(f.work().join("b.txt"), "peer\n").unwrap();
    git(&f.work(), &["add", "b.txt"]);
    f
}

fn check_indexes(f: &Fixture) {
    assert!(!Path::new(f.read(".git/hook-index").trim()).exists());
    assert_eq!(git(&f.work(), &["show", ":b.txt"]), "peer\n");
    assert_eq!(git(&f.work(), &["show", "HEAD:b.txt"]), "beta\n");
}

pub(super) fn git_hook_command(f: &Fixture, intercept: &str) -> Process {
    let bin = f.base.join("bin");
    fs::create_dir(&bin).unwrap();
    let shim = bin.join("git");
    support::write_executable(
        &shim,
        format!(
            r#"#!/bin/sh
PATH=${{PATH#*:}}
case " $* " in
  {intercept}
esac
exec git "$@"
"#
        ),
    );
    let path = std::env::join_paths(
        std::iter::once(bin).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let mut cmd = f.commit_command(ALICE, "Alice");
    cmd.env("PATH", path).current_dir(f.work());
    cmd
}

#[test]
fn hook_streams_both_outputs_before_it_can_approve() {
    let f = staged_peer();
    let body = format!(
        "{PRIVATE}\ntest \"$#\" = 0\nhead -c 131072 /dev/zero\necho ready >&2\nread -r ack < .git/ack\ntest \"$ack\" = seen"
    );
    f.hooks(&[("pre-commit", &body)]);
    let fifo = f.work().join(".git/ack");
    assert!(
        Process::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    let mut ack = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&fifo)
        .unwrap();
    let diagnostics = f.base.join("diagnostics");
    let mut child = git_hook_command(&f, "")
        .stderr(fs::File::create(&diagnostics).unwrap())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    let live = loop {
        let bytes = fs::read(&diagnostics).unwrap();
        if bytes.ends_with(b"ready\n")
            || Instant::now() >= until
            || child.try_wait().unwrap().is_some()
        {
            break bytes;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    writeln!(ack, "seen").unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(live.ends_with(b"ready\n"), "missing live hook stderr");
    assert_eq!(live.iter().filter(|b| **b == 0).count(), 131072);
    assert!(output.status.success());
    assert!(!output.stdout.contains(&0));
    assert_eq!(f.subjects(), "Alice\nstart\n");
    check_indexes(&f);
}

#[test]
fn hook_refusal_preserves_the_index_and_relays_the_reason() {
    let f = staged_peer();
    let body = format!(
        "{PRIVATE}\ntest \"$#\" = 1\ntest \"$(cat \"$1\")\" = Alice\necho owner-refusal >&2\nexit 23"
    );
    f.hooks(&[("commit-msg", &body)]);
    let index = fs::read(f.work().join(".git/index")).unwrap();
    let out = git_hook_command(&f, "").output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let error = String::from_utf8(out.stderr).unwrap();
    assert!(
        error.contains("owner-refusal") && error.contains("commit-msg hook refused"),
        "{error}"
    );
    assert_eq!(fs::read(f.work().join(".git/index")).unwrap(), index);
    assert_eq!(f.subjects(), "start\n");
    check_indexes(&f);
}

#[test]
fn lost_hook_status_reports_a_changed_head_without_replaying_the_hook() {
    let f = staged_peer();
    let old = git(&f.work(), &["rev-parse", "HEAD"]);
    let new = git(
        &f.work(),
        &[
            "commit-tree",
            "HEAD^{tree}",
            "-p",
            "HEAD",
            "-m",
            "hook update",
        ],
    );
    let body = format!(
        "{PRIVATE}\necho ran >> .git/pre\ngit update-ref HEAD {} {}",
        new.trim(),
        old.trim()
    );
    f.hooks(&[("pre-commit", &body)]);
    let index = fs::read(f.work().join(".git/index")).unwrap();
    let output = git_hook_command(
        &f,
        r#"*" pre-commit -- "*) git "$@" || exit $?; kill -TERM $$ ;;"#,
    )
    .output()
    .unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        error.contains(new.trim()) && error.contains("pre-commit"),
        "{error}"
    );
    assert!(!error.contains("nothing was committed"), "{error}");
    assert_eq!(f.subjects(), "hook update\nstart\n");
    assert_eq!(f.read(".git/pre"), "ran\n");
    assert_eq!(fs::read(f.work().join(".git/index")).unwrap(), index);
    check_indexes(&f);
}

#[test]
fn lost_update_ref_status_recognizes_the_commit_and_runs_post_commit_once() {
    for advanced in [false, true] {
        let f = staged_peer();
        f.hooks(&[
            ("pre-commit", PRIVATE),
            ("post-commit", "echo ran >> .git/post"),
        ]);
        let after_update = if advanced {
            r#"next=$(git commit-tree 'HEAD^{tree}' -p HEAD -m later) && git update-ref HEAD "$next" HEAD || exit 1"#
        } else {
            ":"
        };
        let intercept =
            format!(r#"*" update-ref "*) git "$@" || exit $?; {after_update}; kill -TERM $$ ;;"#);
        let output = git_hook_command(&f, &intercept).output().unwrap();
        assert!(output.status.success(), "{}", said(&output));
        assert_eq!(
            f.subjects(),
            if advanced {
                "later\nAlice\nstart\n"
            } else {
                "Alice\nstart\n"
            }
        );
        assert_eq!(f.read(".git/post"), "ran\n");
        assert_eq!(git(&f.work(), &["show", ":a.txt"]), "alpha, by Alice\n");
        check_indexes(&f);
    }
}

#[test]
fn a_hook_is_started_by_git_and_finds_what_git_brings() {
    let f = staged_peer();
    f.hooks(&[("pre-commit", ". git-sh-setup\necho ran >> .git/pre")]);
    let output = f.commit_mine(ALICE, "Alice");
    assert!(output.status.success(), "{}", said(&output));
    assert_eq!(f.read(".git/pre"), "ran\n");
}

#[test]
fn a_hooks_folder_without_a_name_is_no_hooks_folder() {
    let f = staged_peer();
    f.git_dir_hooks(&[("pre-commit", "exit 1")]);
    git(&f.work(), &["config", "core.hooksPath", ""]);
    let output = f.commit_mine(ALICE, "Alice");
    assert!(output.status.success(), "{}", said(&output));
}

#[test]
fn a_git_that_knows_no_hooks_in_the_settings_runs_the_file() {
    let f = staged_peer();
    f.git_dir_hooks(&[("pre-commit", "echo ran >> .git/pre")]);
    git(&f.work(), &["config", "hook.mine.event", "pre-commit"]);
    git(&f.work(), &["config", "hook.mine.command", "exit 1"]);
    let output = f.commit_mine_with_path(ALICE, "Alice", &f.old_git());
    assert!(output.status.success(), "{}", said(&output));
    assert_eq!(f.read(".git/pre"), "ran\n");
}
