use super::*;

impl Fixture {
    fn seen_call(&self, session: &str, call: &str, command: &str) -> Run {
        let pre = self.bash(session, "PreToolUse", call, command);
        assert_eq!(pre.reason, None, "{pre:?}");
        git(
            &self.work(),
            &["config", "alias.sh", &format!("!{command}")],
        );
        git(&self.work(), &["sh"]);
        self.bash(session, "PostToolUse", call, command)
    }

    fn write_as_a_person(&self, file: &str, line: &str) {
        let text = self.read(file) + line;
        fs::write(self.work().join(file), text).unwrap();
    }
}

#[test]
fn a_command_that_moved_head_holds_nothing_it_did_not_change() {
    let f = Fixture::new();
    let work = f.work();
    git(&work, &["branch", "side"]);
    let commit = "git commit -qm b b.txt shared.txt";
    f.edit(ALICE, "alice", "a.txt", "alpha", "alpha, by Alice");
    f.edit(BOB, "bob", "b.txt", "beta", "beta, by Bob");
    f.write_as_a_person("shared.txt", "by hand\n");
    let merge = "git merge -qm m $(git commit-tree -p side -m s side^{tree})";
    for (call, command) in [("commit", "git commit -qm a a.txt"), ("merge", merge)] {
        let post = f.seen_call(ALICE, call, command);
        assert_eq!(f.bash(BOB, "PreToolUse", call, commit).reason, None);
        assert_eq!(post.coverage, "shell_unchanged", "{post:?}");
    }
    assert!(f.subjects().starts_with("m\n"), "{}", f.subjects());
}

#[test]
fn what_a_command_that_moved_head_left_uncommitted_is_its_sessions() {
    let f = Fixture::new();
    f.edit(ALICE, "alice", "a.txt", "alpha", "alpha, by Alice");
    f.edit(BOB, "bob", "b.txt", "beta", "beta, by Bob");
    let back = "git commit -qm a a.txt && echo one >> shared.txt && git reset -q --soft HEAD~1";
    let more = "git commit -qm a a.txt && echo two >> shared.txt";
    for (call, command) in [("back", back), ("more", more)] {
        let post = f.seen_call(ALICE, call, command);
        assert_eq!(post.coverage, "shell_observed", "{post:?}");
        assert!(post.detail.starts_with("1 changed file"), "{post:?}");
        let reason = f.bash(BOB, "PreToolUse", call, "git add -A").reason;
        let reason = reason.expect("held");
        assert!(reason.contains("\"shared.txt\" (line"), "{reason}");
    }
}

const BUILD: &str = "make all";

#[test]
fn what_another_wrote_and_committed_during_a_command_is_not_credited_to_it() {
    let cases = [(false, false), (true, false), (false, true)];
    let said = cases.map(|(by_a_person, taken_back)| {
        let f = Fixture::new();
        let commit = "make check && git commit -qam x";
        if !by_a_person {
            f.bash(ALICE, "PreToolUse", "alice", commit);
        }
        if !taken_back {
            f.write_as_a_person("a.txt", "one\n");
        }
        let pre = f.bash(BOB, "PreToolUse", "bob", BUILD);
        assert_eq!(pre.coverage, "shell_observing", "{pre:?}");
        f.write_as_a_person("a.txt", "two\n");
        git(&f.work(), &["commit", "-qam", "x"]);
        if !by_a_person {
            f.bash(ALICE, "PostToolUse", "alice", commit);
        }
        if taken_back {
            git(&f.work(), &["reset", "-q", "--soft", "HEAD~1"]);
        }
        let post = f.bash(BOB, "PostToolUse", "bob", BUILD);
        let (credited, _) = post.detail.split_once(", because").unwrap_or_default();
        (post.coverage, credited.to_owned())
    });
    let nobody = "0 changed file(s) attributed to this session; 1 attributed to no session";
    assert_eq!(said, [(); 3].map(|()| ("contested".into(), nobody.into())));
}

#[test]
fn the_git_processes_after_a_moved_head_do_not_grow_with_the_files() {
    let started = |count: usize| {
        let f = Fixture::new();
        for n in 0..count {
            fs::write(f.work().join(format!("{n}.txt")), format!("{n}\n")).unwrap();
        }
        git(&f.work(), &["add", "."]);
        git(&f.work(), &["commit", "-qm", "many"]);
        let command = "git reset --soft HEAD~1";
        f.bash(ALICE, "PreToolUse", "back", command);
        git(&f.work(), &["reset", "-q", "--soft", "HEAD~1"]);
        let trace = f.base.join("trace");
        let mut hook = support::hook_command(&f.state(), "claude-code", "work", &f.work(), &[]);
        let event = json!({
            "session_id": ALICE, "cwd": f.work(), "hook_event_name": "PostToolUse",
            "tool_name": "Bash", "tool_use_id": "back", "tool_input": {"command": command},
        });
        let post = support::hook_output(hook.env("GIT_TRACE2_EVENT", &trace), &event);
        let said = String::from_utf8(post.stderr).unwrap();
        assert!(said.contains("\"shell_unchanged\""), "{count}: {said}");
        let trace = fs::read_to_string(trace).unwrap();
        trace.matches("\"event\":\"start\"").count()
    };
    assert_eq!(started(1), started(300));
}

#[test]
fn one_file_too_large_to_compare_leaves_the_others_judged() {
    let f = Fixture::new();
    fs::write(f.work().join("large.txt"), "x".repeat(600 * 1024)).unwrap();
    fs::write(f.work().join("same.txt"), "same\n").unwrap();
    git(&f.work(), &["add", "."]);
    git(&f.work(), &["commit", "-qam", "more"]);
    let post = f.seen_call(
        ALICE,
        "back",
        "echo more >> shared.txt && git add . && git reset -q --soft HEAD~1",
    );
    let (credited, _) = post.detail.split_once(", because").unwrap_or_default();
    let one = "1 changed file(s) attributed to this session; 1 attributed to no session";
    assert_eq!(
        (post.coverage.as_str(), credited),
        ("contested", one),
        "{post:?}"
    );
}
