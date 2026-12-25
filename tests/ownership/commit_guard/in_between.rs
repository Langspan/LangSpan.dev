use super::hooks::git_hook_command;
use super::*;

const ONCE: &str = "mkdir .git/once 2>/dev/null";

fn committed_with(f: &Fixture, intercept: &str) -> String {
    let output = git_hook_command(f, intercept).output().unwrap();
    assert!(output.status.success(), "{}", said(&output));
    assert!(f.work().join(".git/once").exists(), "nothing came between");
    said(&output)
}

fn git_starts(f: &Fixture) -> Vec<String> {
    let trace = f.base.join("trace");
    let mut commit = f.commit_command(ALICE, "Alice");
    commit
        .env_remove("GIT_CONFIG_NOSYSTEM")
        .env_remove("GIT_CONFIG_GLOBAL")
        .env("HOME", &f.base)
        .env("GIT_TRACE2_EVENT", &trace);
    let output = commit.output().unwrap();
    assert!(output.status.success(), "{}", said(&output));
    assert_eq!(f.status(), "");
    let trace = fs::read_to_string(trace).unwrap();
    let starts = trace.lines().filter(|l| l.contains("\"event\":\"start\""));
    starts.map(str::to_owned).collect()
}

#[test]
fn an_ordinary_commit_starts_git_as_often_for_eight_files_as_for_one() {
    for count in [1, 8] {
        let f = Fixture::new();
        for n in 0..count {
            fs::write(f.work().join(format!("{n}.txt")), "old\n").unwrap();
        }
        git(&f.work(), &["add", "."]);
        git(&f.work(), &["commit", "-qm", "many"]);
        for n in 0..count {
            f.claude_edits(ALICE, &n.to_string(), &format!("{n}.txt"), "old", "new");
        }
        let starts = git_starts(&f);
        assert_eq!(starts.len(), 13, "{count}: {}", starts.join("\n"));
    }
}

#[test]
fn a_hook_costs_a_commit_one_more_start_of_git() {
    let f = Fixture::new();
    f.git_dir_hooks(&[("pre-commit", "true")]);
    f.claude_edits(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    let starts = git_starts(&f);
    assert_eq!(starts.len(), 14, "{}", starts.join("\n"));
}

#[test]
fn a_hook_that_refused_never_runs_again_when_git_does_not_answer() {
    let f = Fixture::new();
    f.git_dir_hooks(&[("pre-commit", "echo ran >> .git/pre\nexit 1")]);
    f.claude_edits(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    let lost = format!("*\" hook -h \"*) {ONCE}; kill -TERM $$ ;;");
    let output = git_hook_command(&f, &lost).output().unwrap();
    assert!(f.work().join(".git/once").exists(), "{}", said(&output));
    assert_eq!(output.status.code(), Some(1), "{}", said(&output));
    assert_eq!(f.read(".git/pre"), "ran\n");
    assert_eq!(f.subjects(), "start\n");
}

#[test]
fn twenty_commits_of_a_live_peer_cost_one_more_start_than_none() {
    let f = Fixture::new();
    f.claude_reads(BOB, "bob-1", "shared.txt");
    let message = format!("langspan commit --mine claude-code.{BOB}");
    for _ in 0..20 {
        let next = git(
            &f.work(),
            &["commit-tree", "HEAD^{tree}", "-p", "HEAD", "-m", "Bob"],
        );
        git(
            &f.work(),
            &["update-ref", "-m", &message, "HEAD", next.trim()],
        );
    }
    f.claude_edits(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    let starts = git_starts(&f);
    assert_eq!(starts.len(), 14, "{}", starts.join("\n"));
}

#[test]
fn what_somebody_stages_while_the_index_takes_the_commit_stays_staged() {
    let f = Fixture::new();
    f.shared(ALICE, "line 2\n", "line 2, by Alice\n");
    let theirs = numbered().replace("line 18\n", "line 18, staged\n");
    fs::write(f.base.join("theirs"), &theirs).unwrap();
    let said = committed_with(
        &f,
        &format!(
            r#"*" apply "*) if [ -z "$GIT_INDEX_FILE" ] && {ONCE}; then
    git update-index --cacheinfo "100644,$(git hash-object -w '{}'),shared.txt"; fi ;;"#,
            f.base.join("theirs").display()
        ),
    );
    assert!(!said.contains("shared index could not"), "{said}");
    assert_eq!(
        git(&f.work(), &["show", ":shared.txt"]),
        theirs.replace("line 2\n", "line 2, by Alice\n")
    );
}

#[test]
fn a_commit_lands_on_the_branch_that_is_checked_out_when_it_is_made() {
    for (switch, subjects) in [
        ("switch -q -c side", "Alice\nstart\n"),
        ("switch -q side", "Alice\nother\nstart\n"),
    ] {
        let f = Fixture::new();
        if subjects.contains("other") {
            git(&f.work(), &["switch", "-q", "-c", "side"]);
            git(&f.work(), &["commit", "-q", "--allow-empty", "-m", "other"]);
            git(&f.work(), &["switch", "-q", "main"]);
        }
        f.claude_edits(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
        let intercept = format!(r#"*" update-ref "*) {ONCE} && git {switch} ;;"#);
        committed_with(&f, &intercept);
        assert_eq!(f.subjects(), subjects, "{switch}");
        let log = |branch: &str| git(&f.work(), &["log", "--format=%s", branch]);
        assert_eq!(log("side"), subjects, "{switch}");
        assert_eq!(log("main"), "start\n", "{switch}");
        assert_eq!(f.status(), "", "{switch}");
    }
}

#[test]
fn a_commit_without_a_branch_moves_only_head_and_the_first_one_is_the_persons() {
    let f = Fixture::new();
    git(&f.work(), &["switch", "-q", "--detach"]);
    f.claude_edits(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    let output = f.commit_mine(ALICE, "Alice");
    assert!(output.status.success(), "{}", said(&output));
    assert_eq!(f.subjects(), "Alice\nstart\n");
    assert_eq!(f.status(), "");
    assert_eq!(git(&f.work(), &["log", "--format=%s", "main"]), "start\n");

    git(&f.work(), &["switch", "-q", "--orphan", "empty"]);
    f.claude_writes(ALICE, "alice-2", "new.txt", "new\n");
    let output = f.commit_mine(ALICE, "Alice");
    assert!(!output.status.success(), "{}", said(&output));
    assert!(said(&output).contains("no commit yet"), "{}", said(&output));
}

#[test]
fn the_index_takes_what_a_hook_made_of_the_commit() {
    let f = Fixture::new();
    f.hooks(&[(
        "pre-commit",
        "echo formatted >> a.txt\necho made > made.txt\ngit add a.txt made.txt",
    )]);
    f.claude_edits(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    let output = f.commit_mine(ALICE, "Alice");
    assert!(output.status.success(), "{}", said(&output));
    assert_eq!(f.head("a.txt"), "alpha, by Alice\nformatted\n");
    assert_eq!(f.status(), "");
}

#[test]
fn a_repository_with_long_object_names_commits_like_the_others() {
    let f = Fixture::new();
    fs::remove_dir_all(f.work().join(".git")).unwrap();
    git(&f.work(), &["init", "-q", "--object-format=sha256"]);
    git(&f.work(), &["config", "user.name", "Owner"]);
    git(
        &f.work(),
        &["config", "user.email", "owner@example.invalid"],
    );
    git(&f.work(), &["add", "."]);
    git(&f.work(), &["commit", "-qm", "start"]);
    f.shared(ALICE, "line 2\n", "line 2, by Alice\n");
    f.shared(BOB, "line 18\n", "line 18, by Bob\n");
    f.claude_writes(ALICE, "alice-new", "new \"é\".txt", "new\n");
    let output = f.commit_mine(ALICE, "Alice");
    assert!(output.status.success(), "{}", said(&output));
    assert_eq!(f.status(), " M shared.txt\n");
    let mine = numbered().replace("line 2\n", "line 2, by Alice\n");
    assert_eq!(f.head("shared.txt"), mine);
}

#[test]
fn a_line_another_agent_adds_to_a_new_file_meanwhile_is_not_committed() {
    let f = Fixture::new();
    f.claude_writes(ALICE, "alice-1", "new.txt", "by Alice\n");
    let go = f.base.join("go");
    let made = Process::new("mkfifo").arg(&go).status().unwrap();
    assert!(made.success());
    let intercept = format!(
        r#"*" update-index --add "*) {ONCE} && read -r _ < '{}' ;;"#,
        go.display()
    );
    let commit = git_hook_command(&f, &intercept)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    support::wait_until(
        "the new file is about to be staged",
        Duration::from_secs(20),
        || f.work().join(".git/once").exists(),
    );
    f.reread_and_edit(BOB, "bob-1", "new.txt", "by Alice\n", "by Alice\nby Bob\n");
    fs::write(&go, "go\n").unwrap();
    let output = commit.wait_with_output().unwrap();
    assert!(!output.status.success(), "{}", said(&output));
    assert!(said(&output).contains("new.txt"), "{}", said(&output));
    assert_eq!(f.subjects(), "start\n");
    assert_eq!(f.read("new.txt"), "by Alice\nby Bob\n");
}

#[test]
fn what_another_agent_writes_while_no_coordinator_runs_stays_its_own_after_the_restart() {
    let mut f = Fixture::new();
    f.claude_reads(ALICE, "alice-read", "shared.txt");
    let edit = |session: &str, line: u32| {
        let (old, new) = (
            format!("line {line}\n"),
            format!("line {line} by {session}\n"),
        );
        f.claude(session).change("shared.txt", Some(&old), &new)
    };
    let (alices, bobs) = (edit(ALICE, 5), edit(BOB, 15));
    let hook = |f: &Fixture, session: &str, phase: &str, (tool, input): &(&str, Value)| {
        f.claude(session).tool(phase, session, tool, input).coverage
    };
    let written = |f: &Fixture, session: &str, (_, input): &(&str, Value)| {
        let [old, new] = ["old_string", "new_string"].map(|key| input[key].as_str().unwrap());
        let text = f.read("shared.txt").replacen(old, new, 1);
        assert!(text.contains(session));
        fs::write(f.work().join("shared.txt"), text).unwrap();
    };
    assert_eq!(hook(&f, ALICE, "PreToolUse", &alices), "admitted");
    f.stop();
    assert_eq!(hook(&f, BOB, "PreToolUse", &bobs), "unavailable");
    written(&f, BOB, &bobs);
    assert_eq!(hook(&f, BOB, "PostToolUse", &bobs), "unavailable");
    f.start(&[]);
    written(&f, ALICE, &alices);
    assert_eq!(hook(&f, ALICE, "PostToolUse", &alices), "observed");

    f.commits(ALICE, "alice-commit", "Alice");
    let head = f.head("shared.txt");
    assert!(head.contains(ALICE) && !head.contains(BOB), "{head}");
    f.commits(BOB, "bob-commit", "Bob");
    assert_eq!(f.head("shared.txt"), f.read("shared.txt"));
}
