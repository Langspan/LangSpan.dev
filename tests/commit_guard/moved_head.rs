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
