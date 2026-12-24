use super::*;

impl Fixture {
    fn seen_call(&self, session: &str, call: &str, command: &str) -> HookRun {
        let pre = self.claude_bash(session, "PreToolUse", call, command);
        assert_eq!(pre.decision(), None, "{pre:?}");
        git(
            &self.work(),
            &["config", "alias.sh", &format!("!{command}")],
        );
        git(&self.work(), &["sh"]);
        self.claude_bash(session, "PostToolUse", call, command)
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
    f.claude_edits(ALICE, "alice", "a.txt", "alpha", "alpha, by Alice");
    f.claude_edits(BOB, "bob", "b.txt", "beta", "beta, by Bob");
    f.write_as_a_person("shared.txt", "by hand\n");
    let merge = "git merge -qm m $(git commit-tree -p side -m s side^{tree})";
    for (call, command) in [("commit", "git commit -qm a a.txt"), ("merge", merge)] {
        let post = f.seen_call(ALICE, call, command);
        assert_eq!(
            f.claude_bash(BOB, "PreToolUse", call, commit).decision(),
            None
        );
        assert_eq!(post.coverage, "shell_unchanged", "{post:?}");
    }
    assert!(f.subjects().starts_with("m\n"), "{}", f.subjects());
}

#[test]
fn what_a_command_that_moved_head_left_uncommitted_is_its_sessions() {
    let f = Fixture::new();
    f.claude_edits(ALICE, "alice", "a.txt", "alpha", "alpha, by Alice");
    f.claude_edits(BOB, "bob", "b.txt", "beta", "beta, by Bob");
    let back = "git commit -qm a a.txt && echo one >> shared.txt && git reset -q --soft HEAD~1";
    let more = "git commit -qm a a.txt && echo two >> shared.txt";
    for (call, command) in [("back", back), ("more", more)] {
        let post = f.seen_call(ALICE, call, command);
        assert_eq!(post.coverage, "shell_observed", "{post:?}");
        assert!(post.detail.starts_with("1 changed file"), "{post:?}");
        let reason = f
            .claude_bash(BOB, "PreToolUse", call, "git add -A")
            .reason();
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
            f.claude_bash(ALICE, "PreToolUse", "alice", commit);
        }
        if !taken_back {
            f.write_as_a_person("a.txt", "one\n");
        }
        let pre = f.claude_bash(BOB, "PreToolUse", "bob", BUILD);
        assert_eq!(pre.coverage, "shell_observing", "{pre:?}");
        f.write_as_a_person("a.txt", "two\n");
        git(&f.work(), &["commit", "-qam", "x"]);
        if !by_a_person {
            f.claude_bash(ALICE, "PostToolUse", "alice", commit);
        }
        if taken_back {
            git(&f.work(), &["reset", "-q", "--soft", "HEAD~1"]);
        }
        let post = f.claude_bash(BOB, "PostToolUse", "bob", BUILD);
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
        f.claude_bash(ALICE, "PreToolUse", "back", command);
        git(&f.work(), &["reset", "-q", "--soft", "HEAD~1"]);
        let trace = f.base.join("trace");
        let mut hook = support::hook_command(&f.state_dir(), "claude-code", "work", &f.work(), &[]);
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
fn a_large_file_is_compared_like_the_others() {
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
    assert_eq!(post.coverage, "shell_observed", "{post:?}");
    assert!(post.detail.starts_with("1 changed file"), "{post:?}");
}

#[test]
fn a_file_the_command_left_alone_is_not_credited_after_a_reset() {
    type Case = (&'static str, &'static [&'static str], &'static [u8]);
    let large = "x".repeat(600 * 1024).into_bytes().leak();
    let cases: [Case; 5] = [
        ("* text eol=crlf\n", &["core.autocrlf=false"], b"one\r\n"),
        ("", &["core.autocrlf=true"], b"one\r\n"),
        (
            "",
            &["core.autocrlf=false", "core.autocrlf=true"],
            b"one\r\n",
        ),
        (
            "*.txt filter=up\n",
            &["filter.up.clean=tr a-z A-Z"],
            b"one\n",
        ),
        ("", &["core.autocrlf=false"], large),
    ];
    let said = cases.map(|(attributes, settings, content)| {
        let f = Fixture::new();
        let set = |setting: &str| {
            let (name, value) = setting.split_once('=').unwrap();
            git(&f.work(), &["config", name, value]);
        };
        fs::write(f.work().join(".git/info/attributes"), attributes).unwrap();
        set(settings[0]);
        fs::write(f.work().join("new.txt"), content).unwrap();
        git(&f.work(), &["add", "new.txt"]);
        git(&f.work(), &["commit", "-qm", "new", "new.txt"]);
        settings.iter().for_each(|setting| set(setting));
        let reset = "git reset -q --soft HEAD~1";
        f.seen_call(ALICE, "alone", reset).coverage
    });
    assert_eq!(said, [(); 5].map(|()| "shell_unchanged".to_owned()));
}

#[test]
fn a_link_or_a_removed_file_leaves_the_others_judged() {
    let f = Fixture::new();
    std::os::unix::fs::symlink("a.txt", f.work().join("link")).unwrap();
    git(&f.work(), &["add", "."]);
    git(&f.work(), &["config", "core.fileMode", "false"]);
    git(&f.work(), &["update-index", "--chmod=+x", "a.txt"]);
    git(&f.work(), &["commit", "-qm", "more"]);
    let command = "echo more >> shared.txt && rm b.txt && git reset -q --soft HEAD~1";
    let post = f.seen_call(ALICE, "back", command);
    assert_eq!(post.coverage, "shell_observed", "{post:?}");
    assert!(post.detail.starts_with("2 changed file"), "{post:?}");
}

#[test]
fn the_agent_is_told_how_many_files_git_could_not_compare() {
    let f = Fixture::new();
    let names = ["one.txt", "two.txt"];
    for name in names {
        fs::write(f.work().join(name), "same\n").unwrap();
        let file = fs::File::open(f.work().join(name)).unwrap();
        file.set_modified(
            std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000),
        )
        .unwrap();
    }
    git(&f.work(), &["add", "."]);
    git(&f.work(), &["commit", "-qm", "more"]);
    fs::write(
        f.work().join(".git/info/attributes"),
        "one.txt filter=no\ntwo.txt filter=no\n",
    )
    .unwrap();
    git(&f.work(), &["config", "filter.no.clean", "false"]);
    git(&f.work(), &["config", "filter.no.required", "true"]);
    let post = f.seen_call(ALICE, "back", "git reset -q --soft HEAD~1");
    assert_eq!(post.coverage, "contested", "{post:?}");
    let told = post.told();
    assert!(told.contains("could not compare 2 file(s)"), "{told:?}");
}
