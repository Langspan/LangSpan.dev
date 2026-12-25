#![cfg(unix)]

use crate::{
    line_by_itself::{Agent, LIMIT},
    own_folders::{World, developer, said},
    support::{self, Owned, git},
};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

const ONE: &str = "0a0a0a0a-1111-4111-8111-000000000001";
const TWO: &str = "0b0b0b0b-2222-4222-8222-000000000002";

impl World {
    fn hub_folder(&self) -> PathBuf {
        self.base.join("hub")
    }

    fn agreed_to(&self, address: &str, onto: &str) -> Owned {
        let place = support::line_place(&self.base.join("state"), &self.person());
        let gate = serde_json::json!(["sh", "check.sh"]);
        support::person_agreed(&place, address, onto, gate);
        fs::write(self.base.join("state/landing-agreed"), "").unwrap();
        self.coordinator()
    }

    fn starts(&self) -> Owned {
        self.agreed_to(&self.address(), "main")
    }

    fn cloned_anew(&self, how: &[&str]) -> Owned {
        let (person, hub) = (self.person(), self.hub_folder().display().to_string());
        let from = format!("file://{hub}");
        for setting in ["uploadpack.allowFilter", "uploadpack.allowAnySHA1InWant"] {
            git(&self.hub_folder(), &["config", setting, "true"]);
        }
        fs::remove_dir_all(&person).unwrap();
        let clone = [&["clone", "-q"], how, &[from.as_str(), "person"]].concat();
        git(&self.base, &clone);
        git(&person, &["remote", "set-url", "origin", &hub]);
        developer(&person);
        self.agreed_to(&hub, "main")
    }

    fn git_said(&self, at: &Path, words: &[&str]) -> (bool, String) {
        said(self.command("git", at).args(words))
    }

    fn landed(&self, piece: &str) {
        support::wait_until("the piece to land", Duration::from_secs(20), || {
            let is_there = self.on_main().iter().any(|one| one == piece);
            let log = self.lander_said();
            assert!(is_there || !log.contains("is taken out"), "{log}");
            if !is_there {
                eprintln!("{log}");
            }
            is_there
        });
    }

    fn show(&self, what: &str) -> String {
        git(&self.hub_folder(), &["show", what])
    }
}

fn folder(agent: &Agent) -> PathBuf {
    let place = support::line_place(&agent.world.base.join("state"), &agent.world.person());
    support::wait_until("the line to start by itself", LIMIT, || {
        let why = fs::read_to_string(place.join("not-on")).unwrap_or_default();
        assert_eq!(why, "", "the line did not start");
        place.join("on").exists()
    });
    agent.sent_away()
}

fn piece(agent: &Agent, name: &str, text: &str) -> PathBuf {
    let folder = folder(agent);
    next_piece(agent, &folder, name, text);
    folder
}

fn next_piece(agent: &Agent, folder: &Path, name: &str, text: &str) {
    fs::create_dir_all(folder.join(name).parent().unwrap()).unwrap();
    fs::write(folder.join(name), text).unwrap();
    let said = agent.commits(folder, name);
    assert!(said.contains("is on the line."), "{said}");
}

fn writes_on(agent: &Agent, file: &Path) {
    support::wait_until("the write to go through", LIMIT, || {
        let written = agent.write(file, "x\n");
        eprintln!("{written:?}");
        let may_go_on = |why: &String| why.contains("o this again");
        assert!(written.as_ref().err().is_none_or(may_go_on), "{written:?}");
        written.is_ok()
    });
}

#[test]
fn a_main_that_takes_signed_commits_only_takes_every_piece() {
    let world = World::new();
    world.key("");
    support::write_executable(
        world.hub_folder().join("hooks/pre-receive"),
        "#!/bin/sh\nread old new ref\ngit -c gpg.ssh.allowedSignersFile=\"$HOME/signers\" log --format='%G?' $old..$new > ../signed\nif grep -qv G ../signed; then echo 'GH006: commits must have verified signatures' >&2; exit 1; fi\n",
    );
    let person = world.person();
    let unsigned = ["commit", "-q", "--allow-empty", "--no-gpg-sign", "-m", "no"];
    git(&person, &unsigned);
    let (taken, why) = world.git_said(&person, &["push", "origin", "main"]);
    assert!(!taken && why.contains("GH006"), "{why}");
    git(&person, &["reset", "-q", "--hard", "HEAD~1"]);
    let _daemon = world.starts();
    piece(&world.agent(ONE), "a.txt", "a\n");
    piece(&world.agent(TWO), "b.txt", "b\n");
    world.landed("a.txt");
    world.landed("b.txt");
    let signed = fs::read_to_string(world.base.join("signed")).unwrap();
    assert!(!signed.is_empty());
}

#[test]
fn a_project_with_large_files_lands_where_their_program_was_never_installed() {
    let world = World::new();
    let pointer = "version https://git-lfs.github.com/spec/v1\noid sha256:4d7a214614ab2935c943f9e0ff69d22eadbb8f32b1258daaa5e2ca24d17e2393\nsize 12345\n";
    world.project(&[
        (
            ".gitattributes",
            "*.bin filter=lfs diff=lfs merge=lfs -text\n",
        ),
        ("big.bin", pointer),
    ]);
    let _daemon = world.starts();
    let folder = piece(&world.agent(ONE), "a.txt", "a\n");
    world.landed("a.txt");
    assert_eq!(git(&folder, &["status", "--porcelain"]), "");
    assert_eq!(world.show("main:big.bin"), pointer);
}

#[test]
fn where_the_program_for_large_files_is_gone_the_agent_hears_why_and_can_write() {
    let world = World::new();
    world.project(&[
        (".gitattributes", "*.bin filter=lfs -text\n"),
        ("big.bin", "oid 1\n"),
    ]);
    world.set(&[
        ("filter.lfs.clean", "gone-git-lfs clean -- %f"),
        ("filter.lfs.smudge", "gone-git-lfs smudge -- %f"),
        ("filter.lfs.process", "gone-git-lfs filter-process"),
        ("filter.lfs.required", "true"),
    ]);
    let _daemon = world.starts();
    let agent = world.agent(ONE);
    let place = support::line_place(&world.base.join("state"), &world.person());
    support::wait_until("the line to start by itself", LIMIT, || {
        place.join("on").exists()
    });
    let mine = world.person().join("mine.txt");
    let refused = agent.write(&mine, "x\n").unwrap_err();
    assert!(refused.contains("gone-git-lfs"), "{refused}");
    agent.write(&mine, "x\n").unwrap();
    assert_eq!(fs::read_to_string(mine).unwrap(), "x\n");
}

#[test]
fn a_clone_without_its_old_history_lands_like_any_other() {
    let world = World::new();
    let person = world.person();
    world.project(&[("old.txt", "one\n")]);
    git(&person, &["push", "-q", "origin", "main:long"]);
    world.project(&[("old.txt", "two\n")]);
    let _daemon = world.cloned_anew(&["--depth=1"]);
    let agent = world.agent(ONE);
    let folder = piece(&agent, "old.txt", "three\n");
    world.landed("old.txt");

    world.main_gets_text("theirs.txt", "x\n");
    let elsewhere = world.base.join("elsewhere");
    git(&elsewhere, &["checkout", "-q", "-b", "long", "origin/long"]);
    fs::write(elsewhere.join("long.txt"), "x\n").unwrap();
    git(&elsewhere, &["add", "long.txt"]);
    git(&elsewhere, &["commit", "-qm", "long.txt"]);
    git(&elsewhere, &["checkout", "-q", "main"]);
    git(
        &elsewhere,
        &["merge", "-q", "--no-ff", "-m", "merged", "long"],
    );
    git(&elsewhere, &["push", "-q", "origin", "main"]);
    next_piece(&agent, &folder, "b.txt", "b\n");
    world.landed("b.txt");
    let two = world.agent(TWO);
    let other = two.sent_away();
    assert!(other.join("long.txt").exists());
    assert!(person.join(".git/shallow").exists());

    world.holds_the_check();
    next_piece(&two, &other, "old.txt", "four\n");
    support::wait_until("the check to run", LIMIT, || world.base.join("at").exists());
    git(&person, &["fetch", "-q", "--depth=1", &hub(&world), "main"]);
    next_piece(&agent, &folder, "c.txt", "c\n");
    world.check_goes_on();
    world.landed("c.txt");
    assert_eq!(world.show("main:old.txt"), "four\n");
    for file in ["theirs.txt", "long.txt", "b.txt"] {
        assert!(!world.show(&format!("main:{file}")).is_empty());
    }
}

#[test]
fn a_commit_whose_parent_is_cut_off_puts_nothing_old_back() {
    let world = World::new();
    let person = world.person();
    world.project(&[("old.txt", "one\n"), ("gone.txt", "x\n")]);
    git(&person, &["checkout", "-q", "-b", "long"]);
    world.put(&[("long.txt", "x\n")]);
    git(&person, &["add", "."]);
    git(&person, &["commit", "-q", "--no-verify", "-m", "long.txt"]);
    git(&person, &["push", "-q", "origin", "long"]);
    git(&person, &["checkout", "-q", "main"]);
    git(&person, &["rm", "-q", "gone.txt"]);
    world.project(&[("new.txt", "two\n")]);
    let _daemon = world.cloned_anew(&["--depth=1"]);
    folder(&world.agent(ONE));
    git(
        &person,
        &["fetch", "-q", "--depth=1", &hub(&world), "long:long"],
    );
    let (done, text) = world.land(&["long"]);
    assert!(!done && text.contains("`git fetch --unshallow`"), "{text}");
    git(&person, &["fetch", "-q", "--unshallow", "origin"]);
    let (done, text) = world.land(&["long"]);
    assert!(done, "{text}");
    let files = git(&world.hub_folder(), &["ls-tree", "--name-only", "main"]);
    assert!(
        files.contains("long.txt") && !files.contains("gone.txt"),
        "{files}"
    );
}

fn hub(world: &World) -> String {
    format!("file://{}", world.hub_folder().display())
}

#[test]
fn pieces_land_from_a_clone_without_all_files() {
    let world = World::new();
    world.project(&[("old.txt", "one\n"), ("deep/other.txt", "other\n")]);
    world.project(&[("old.txt", "two\n")]);
    let _daemon = world.cloned_anew(&["--filter=blob:none"]);
    let missing = ["rev-list", "--objects", "--all", "--missing=print"];
    assert!(git(&world.person(), &missing).contains("\n?"));
    let agent = world.agent(ONE);
    let folder = piece(&agent, "a.txt", "a\n");
    world.landed("a.txt");
    next_piece(&agent, &folder, "deep/other.txt", "two\n");
    world.landed("deep/other.txt");
    assert_eq!(world.show("main:deep/other.txt"), "two\n");
}

#[test]
fn what_a_commit_hook_changes_is_what_lands() {
    let world = World::new();
    world.script(
        "person/.git/hooks/pre-commit",
        "#!/bin/sh\nfor f in $(git diff --cached --name-only); do tr a-z A-Z < $f > $f.new && mv $f.new $f && git add $f; done\n",
    );
    let _daemon = world.starts();
    let folder = piece(&world.agent(ONE), "a.txt", "small\n");
    world.landed("a.txt");
    assert_eq!(world.show("main:a.txt"), "SMALL\n");
    assert_eq!(git(&folder, &["status", "--porcelain"]), "");
}

#[test]
fn a_rule_for_messages_holds_in_the_folder_and_its_additions_land() {
    let world = World::new();
    world.script(
        "person/.git/hooks/commit-msg",
        "#!/bin/sh\ngrep -q '^feat: ' $1 || { echo 'a message begins with feat:' >&2; exit 1; }\necho >> $1; echo 'Change-Id: I1' >> $1\n",
    );
    let _daemon = world.starts();
    let agent = world.agent(ONE);
    let folder = folder(&agent);
    fs::write(folder.join("a.txt"), "a\n").unwrap();
    git(&folder, &["add", "a.txt"]);
    let (made, text) = world.git_said(&folder, &["commit", "-m", "a"]);
    assert!(!made && text.contains("begins with feat:"), "{text}");
    let (made, text) = world.git_said(&folder, &["commit", "-m", "feat: a"]);
    assert!(made, "{text}");
    agent.hears(&folder, "is on the line.");
    world.landed("feat: a");
    let message = git(&world.hub_folder(), &["log", "-1", "--format=%B", "main"]);
    assert!(
        message.starts_with("feat: a\n\nChange-Id: I1\n"),
        "{message}"
    );
}

#[test]
fn in_a_project_with_submodules_agents_write_on_and_commit_as_before() {
    let world = World::new();
    git(&world.base, &["clone", "-q", "hub", "lib"]);
    let lib = world.base.join("lib").display().to_string();
    let allow = "protocol.file.allow=always";
    let add = ["-c", allow, "submodule", "add", "-q", &lib, "lib"];
    git(&world.person(), &add);
    world.project(&[]);
    let _daemon = world.starts();
    let agent = world.agent(ONE);
    for file in ["mine.txt", "lib/mine.txt"] {
        let file = world.person().join(file);
        writes_on(&agent, &file);
        let (at, name) = (file.parent().unwrap(), "mine.txt");
        developer(at);
        git(at, &["add", name]);
        let (made, text) = world.git_said(at, &["commit", "-m", name]);
        assert!(made && !text.contains("line"), "{text}");
    }
}

#[test]
fn an_agent_that_works_in_a_submodule_writes_on() {
    let world = World::new();
    fs::rename(world.person(), world.base.join("lib")).unwrap();
    git(&world.base, &["init", "-q", "-b", "main", "whole"]);
    let whole = world.base.join("whole");
    let from = world.hub_folder().display().to_string();
    let allow = "protocol.file.allow=always";
    let add = ["-c", allow, "submodule", "add", "-q", &from, "person"];
    git(&whole, &add);
    std::os::unix::fs::symlink("whole/person", world.person()).unwrap();
    let inner = fs::canonicalize(world.person()).unwrap();
    developer(&inner);
    assert!(inner.join(".git").is_file());
    fs::write(world.base.join("state/landing-agreed"), "").unwrap();
    let _daemon = world.coordinator();
    let agent = world.agent(ONE);
    writes_on(&agent, &inner.join("mine.txt"));
}

#[test]
fn a_piece_lands_from_a_checkout_of_a_part_of_the_project() {
    let world = World::new();
    world.project(&[("app/one.txt", "1\n"), ("site/two.txt", "2\n")]);
    git(&world.person(), &["sparse-checkout", "set", "app"]);
    assert!(!world.person().join("site").exists());
    let _daemon = world.starts();
    let agent = world.agent(ONE);
    let folder = piece(&agent, "app/a.txt", "a\n");
    world.landed("app/a.txt");
    next_piece(&agent, &folder, "app/one.txt", "one\n");
    world.landed("app/one.txt");
    assert_eq!(git(&folder, &["status", "--porcelain"]), "");
    assert_eq!(world.show("main:site/two.txt"), "2\n");
    assert!(!world.person().join("site").exists());
}

#[test]
fn a_fork_whose_main_is_called_trunk_gets_the_pieces_and_its_upstream_none() {
    let world = World::new();
    let policy = r#"{"version":1,"onto":"trunk","gate":["sh","check.sh"],"timeout_s":60}"#;
    world.project(&[(".langspan/land.json", policy)]);
    git(&world.hub_folder(), &["branch", "-m", "main", "trunk"]);
    git(&world.base, &["clone", "-q", "--bare", "hub", "upstream"]);
    let person = world.person();
    git(&person, &["branch", "-m", "main", "trunk"]);
    git(&person, &["remote", "add", "upstream", "../upstream"]);
    git(&person, &["fetch", "-q", "--all", "--prune"]);
    git(
        &person,
        &["branch", "-q", "--set-upstream-to=upstream/trunk"],
    );
    git(&person, &["remote", "set-head", "upstream", "trunk"]);
    let _daemon = world.agreed_to(&world.address(), "trunk");
    piece(&world.agent(ONE), "a.txt", "a\n");
    let subjects = |hub: &str| git(&world.base.join(hub), &["log", "--format=%s", "trunk"]);
    support::wait_until("the piece to land", LIMIT, || {
        subjects("hub").starts_with("a.txt\n")
    });
    assert!(!subjects("upstream").contains("a.txt"));
}

#[test]
fn line_ends_and_encodings_of_the_project_stay_as_it_sets_them() {
    let world = World::new();
    let attributes =
        "*.txt text\n*.bat text eol=crlf\n*.ps1 text working-tree-encoding=UTF-16LE eol=crlf\n";
    world.project(&[(".gitattributes", attributes), ("run.bat", "one\r\n")]);
    let _daemon = world.starts();
    let agent = world.agent(ONE);
    let folder = piece(&agent, "run.bat", "one\r\ntwo\r\n");
    world.landed("run.bat");
    assert_eq!(world.show("main:run.bat"), "one\ntwo\n");
    let wide: Vec<u8> = "hé\r\n".encode_utf16().flat_map(u16::to_le_bytes).collect();
    fs::write(folder.join("a.ps1"), &wide).unwrap();
    agent.commits(&folder, "a.ps1");
    world.landed("a.ps1");
    assert_eq!(world.show("main:a.ps1"), "hé\n");
    let other = self::folder(&world.agent(TWO));
    assert_eq!(fs::read(other.join("run.bat")).unwrap(), b"one\r\ntwo\r\n");
    assert_eq!(fs::read(other.join("a.ps1")).unwrap(), wide);
    assert_eq!(git(&other, &["status", "--porcelain"]), "");
}
