#![cfg(unix)]

use crate::{
    line_by_itself::LIMIT,
    own_folders::{World, said},
    support::{self, git},
};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
};

const ONE: &str = "0a0a0a0a-1111-4111-8111-000000000001";

impl World {
    fn folder_of_0_71(&self, name: &str) -> PathBuf {
        self.folder_of(&self.person(), name)
    }

    fn folder_of(&self, person: &Path, name: &str) -> PathBuf {
        let all = "state/folders/person-0a1b2c3d";
        let folder = self.base.join(all).join(name);
        fs::create_dir_all(folder.parent().unwrap()).unwrap();
        let path = folder.to_str().unwrap();
        git(person, &["worktree", "add", "-q", "--detach", path]);
        git(
            &folder,
            &["update-ref", "refs/worktree/langspan/base", "HEAD"],
        );
        let notes = person.join(".git/worktrees").join(name);
        let tip = git(&folder, &["rev-parse", "HEAD"]);
        fs::write(notes.join("langspan-given"), tip).unwrap();
        fs::write(notes.join("langspan-session"), format!("claude-code.{ONE}")).unwrap();
        folder
    }

    fn doctor(&self) -> String {
        let mut doctor = self.command(support::langspan_executable(), &self.person());
        said(doctor.args(["doctor", "--home"]).arg(&self.base)).1
    }

    fn commits_with_its_hooks(&self, at: &Path) -> String {
        let commit = ["commit", "--allow-empty", "-m", "x"];
        let (made, text) = said(self.command("git", at).args(commit));
        assert!(made, "{text}");
        text
    }

    fn hook_of_0_71(&self, more: &str) -> PathBuf {
        let (person, state) = (self.person(), self.base.join("state"));
        let program =
            langspan::install::installed_executable(&support::langspan_executable()).unwrap();
        let program = program.to_str().unwrap();
        let command = format!(
            "git rev-parse -q --verify refs/worktree/langspan/base >/dev/null || exit 0; unset $(git rev-parse --local-env-vars); [ -x '{program}' ] || {{ echo 'langspan is not installed there: this commit is not on the line' >&2; exit 0; }}; '{program}' --state-dir '{}' line follow || :",
            state.display()
        );
        let file = person.join(".git/hooks/post-commit");
        let text = format!(
            "#!/bin/sh\n# langspan-git-hook v1\n# Written by `langspan line on`; `langspan uninstall` removes it.\n{command}\n{more}"
        );
        let write = "printf %s \"$TEXT\" > \"$0\" && chmod +x \"$0\"";
        let mut sh = self.command("sh", &person);
        assert!(said(sh.args(["-c", write]).arg(&file).env("TEXT", text)).0);
        fs::write(
            state.join("push-hook-files"),
            format!("{}\n", file.display()),
        )
        .unwrap();
        let set = |key: &str, value: &str| {
            let key = format!("hook.langspan-line.{key}");
            git(&person, &["config", "--local", &key, value]);
        };
        set("command", &(command + more.trim_end()));
        set("event", "post-commit");
        fs::write(
            self.place().join("hook-is-set-in"),
            person.to_str().unwrap(),
        )
        .unwrap();
        file
    }

    fn hook_is_set(&self) -> bool {
        let settings = fs::read_to_string(self.person().join(".git/config")).unwrap();
        settings.contains("langspan-line")
    }
}

#[test]
fn work_in_a_folder_of_0_71_is_not_left_behind_in_silence() {
    let world = World::new();
    world.on();
    let old = world.folder_of_0_71("claude-code-11111111");
    let empty = world.folder_of_0_71("claude-code-22222222");
    fs::remove_dir_all(&empty).unwrap();
    fs::create_dir(&empty).unwrap();
    fs::write(old.join("done.txt"), "x\n").unwrap();
    git(&old, &["add", "done.txt"]);
    git(&old, &["commit", "-q", "-m", "done.txt"]);
    let commit = git(&old, &["rev-parse", "--short=12", "HEAD"]);
    fs::write(old.join("draft.txt"), "x\n").unwrap();

    let _daemon = world.coordinator();
    let agent = world.agent(ONE);
    let refusal = agent.write(&old.join("more.txt"), "x\n").unwrap_err();
    let land = format!("langspan land {}`", commit.trim());
    for part in [&*land, "Not committed: draft.txt."] {
        assert!(refusal.contains(part), "{refusal}");
    }
    for cwd in [&world.person(), &old] {
        let command = format!("cd {} && git add . && git commit -m x", old.display());
        let shell = agent.event("PreToolUse", cwd, "Bash", &json!({"command": command}));
        let shell = shell["hookSpecificOutput"]["permissionDecisionReason"].as_str();
        assert_eq!(shell, Some(&*refusal), "in {}", cwd.display());
    }
    let away = json!({"command": format!("cd {} && ls", world.person().display())});
    let away = agent.event("PreToolUse", &old, "Bash", &away);
    assert!(!away.to_string().contains("deny"), "{away}");

    let new = agent.sent_away();
    assert_ne!(new.parent(), old.parent(), "never the place of an old one");
    let (landed, text) = world.land(&[commit.trim()]);
    assert!(landed, "{text}");
    assert!(world.on_main().contains(&"done.txt".into()));
    let refusal = agent.write(&old.join("more.txt"), "x\n").unwrap_err();
    assert!(!refusal.contains("Not on main yet"), "{refusal}");

    let doctor = world.doctor();
    assert!(doctor.contains(old.to_str().unwrap()), "{doctor}");
    assert!(!doctor.contains(empty.to_str().unwrap()), "{doctor}");
    let (purged, text) = world.uninstall(true);
    assert!(!purged && text.contains(old.to_str().unwrap()), "{text}");
    fs::remove_file(old.join("draft.txt")).unwrap();
    let doctor = world.doctor();
    assert!(!doctor.contains("0.71.0"), "{doctor}");
    assert!(old.join("done.txt").exists(), "it stays");

    let person = world.person();
    git(&person, &["config", "status.showUntrackedFiles", "no"]);
    fs::write(person.join(".git/info/exclude"), "ignored.*\n").unwrap();
    for only_here in ["late.txt", "ignored.cfg"] {
        fs::write(old.join(only_here), "x\n").unwrap();
        let doctor = world.doctor();
        assert!(doctor.contains(old.to_str().unwrap()), "{only_here}");
        let (purged, text) = world.uninstall(true);
        assert!(!purged, "{only_here}: {text}");
        fs::remove_file(old.join(only_here)).unwrap();
    }
}

#[test]
fn a_folder_of_0_71_that_cannot_be_read_is_named_and_stays() {
    let world = World::new();
    world.on();
    let old = world.folder_of_0_71("claude-code-11111111");
    fs::write(old.join("draft.txt"), "x\n").unwrap();
    fs::remove_file(old.join(".git")).unwrap();
    let _daemon = world.coordinator();
    let agent = world.agent(ONE);
    let refusal = agent.write(&old.join("more.txt"), "x\n").unwrap_err();
    assert!(refusal.contains("cannot be read"), "{refusal}");
    assert!(world.doctor().contains(old.to_str().unwrap()));
    assert!(!world.uninstall(true).0);
    assert!(old.join("draft.txt").exists());
}

#[test]
fn a_folder_of_0_71_runs_nothing_and_shows_what_git_was_told_to_overlook() {
    let world = World::new();
    world.on();
    let old = world.folder_of_0_71("claude-code-11111111");
    let is_named = || world.doctor().contains(old.to_str().unwrap());
    assert!(!is_named());
    git(&old, &["update-index", "--skip-worktree", "shared.txt"]);
    fs::write(old.join("shared.txt"), "hidden\n").unwrap();
    assert!(is_named(), "a hidden change");
    git(&old, &["update-index", "--no-skip-worktree", "shared.txt"]);
    git(&old, &["checkout", "-q", "shared.txt"]);
    assert!(!is_named());

    let (sub, ran) = (old.join("sub"), world.base.join("ran"));
    git(&old, &["init", "-q", "sub"]);
    fs::write(sub.join(".gitattributes"), "* filter=x\n").unwrap();
    git(&sub, &["add", "."]);
    git(&sub, &["commit", "-qm", "sub"]);
    git(&old, &["add", "sub"]);
    let clean = format!("touch '{}'; cat", ran.display());
    git(&sub, &["config", "filter.x.clean", &clean]);
    fs::write(sub.join(".gitattributes"), "* filter=y\n* filter=x\n").unwrap();
    assert!(is_named(), "a repository inside");
    assert!(!ran.exists(), "a program of that repository ran");
}

#[test]
fn a_session_gets_out_of_a_folder_of_0_71_into_a_path_with_a_space() {
    let world = World::new();
    world.on();
    let person = world.cloned("hub", "my person");
    fs::create_dir_all(support::line_place(&world.base.join("state"), &person)).unwrap();
    let old = world.folder_of(&person, "claude-code-11111111");
    let agent = world.agent(ONE);
    let refusal = agent.write(&old.join("more.txt"), "x\n").unwrap_err();
    let way = refusal.split('`').nth(1).unwrap();
    assert!(way.contains("my person"), "{refusal}");
    let out = json!({"command": format!("{way} git log")});
    let out = agent.event("PreToolUse", &old, "Bash", &out).to_string();
    assert!(!out.contains("deny"), "{out}");
}

#[test]
fn the_commit_hook_of_0_71_goes_when_the_coordinator_starts() {
    let world = World::new();
    world.on();
    let old = world.folder_of_0_71("claude-code-11111111");
    let file = world.hook_of_0_71("");
    let said = world.commits_with_its_hooks(&old);
    assert!(said.contains("not a folder of this LangSpan"), "{said}");
    let _daemon = world.coordinator();
    support::wait_until("the hook to go", LIMIT, || {
        !file.exists() && !world.hook_is_set()
    });
    let said = world.commits_with_its_hooks(&old);
    assert!(!said.contains("LangSpan"), "{said}");
}

#[test]
fn an_uninstall_takes_the_hook_of_0_71_too() {
    let world = World::new();
    world.on();
    let file = world.hook_of_0_71("");
    let (done, text) = world.uninstall(false);
    assert!(done && text.contains("hook.langspan-line"), "{text}");
    assert!(!file.exists() && !world.hook_is_set());
}

#[test]
fn an_uninstall_takes_the_hook_that_names_an_earlier_place_of_the_program() {
    let world = World::new();
    world.on();
    let file = world.hook_of_0_71("");
    let old = fs::read_to_string(&file).unwrap();
    let now = langspan::install::installed_executable(&support::langspan_executable()).unwrap();
    let before = old.replace(now.to_str().unwrap(), "/opt/before/bin/langspan");
    assert_ne!(before, old);
    fs::write(&file, &before).unwrap();
    let command = before.lines().nth(3).unwrap();
    let key = "hook.langspan-line.command";
    git(&world.person(), &["config", key, command]);
    let (done, text) = world.uninstall(false);
    assert!(done, "{text}");
    assert!(!file.exists() && !world.hook_is_set(), "{text}");
}

#[test]
fn an_uninstall_keeps_a_changed_third_line_and_a_prefixed_command() {
    let world = World::new();
    world.on();
    let file = world.hook_of_0_71("");
    let old = fs::read_to_string(&file).unwrap();
    let changed = old.replace(old.lines().nth(2).unwrap(), "./notify-team");
    fs::write(&file, &changed).unwrap();
    let key = "hook.langspan-line.command";
    let command = format!("./notify-team; {}", old.lines().nth(3).unwrap());
    git(&world.person(), &["config", key, &command]);
    let (done, text) = world.uninstall(false);
    assert!(done, "{text}");
    assert!(file.exists() && world.hook_is_set(), "{text}");
    assert_eq!(fs::read_to_string(file).unwrap(), changed);
    assert_eq!(git(&world.person(), &["config", key]).trim_end(), command);
}

#[test]
fn a_hook_of_0_71_with_a_command_of_the_person_stays() {
    let world = World::new();
    world.on();
    let file = world.hook_of_0_71("echo theirs\n");
    let before = fs::read_to_string(&file).unwrap();
    let daemon = world.coordinator();
    let note = world.place().join("hook-is-set-in");
    support::wait_until("the look at the hook", LIMIT, || !note.exists());
    drop(daemon);
    let (done, text) = world.uninstall(false);
    assert!(done, "{text}");
    assert_eq!(fs::read_to_string(&file).unwrap(), before);
    assert!(world.hook_is_set());
}

#[test]
#[ignore = "needs the program of 0.71.0, named by LANGSPAN_0_71"]
fn an_update_from_the_real_0_71_loses_nothing() {
    let old = std::env::var_os("LANGSPAN_0_71").expect("LANGSPAN_0_71 names the program");
    let world = World::after_setup();
    let person = world.person();
    let program = world.base.join("langspan");
    fs::copy(old, &program).unwrap();
    let run = |at: &Path, args: &[&str]| said(world.command(&program, at).args(args));
    assert!(run(&person, &["--version"]).1.contains("0.71.0"));
    let starts = || {
        let mut daemon = world.command(&program, &world.base);
        let daemon = support::Owned::spawn(daemon.arg("daemon"));
        support::wait_until("the coordinator", LIMIT, || run(&person, &["status"]).0);
        daemon
    };
    let hook = |phase: &str, tool: &str, input: &serde_json::Value| {
        let mut hook = world.command(&program, &person);
        hook.args(["hook", "claude-code", "--budget-ms", "4000"]);
        let event = json!({"session_id": ONE, "cwd": person, "hook_event_name": phase,
            "tool_name": tool, "tool_use_id": "one", "tool_input": input, "source": "startup"});
        let said = support::hook_output(&mut hook, &event).stdout;
        String::from_utf8(said).unwrap()
    };
    let (started, text) = run(&person, &["line", "start"]);
    let its_hook = person.join(".git/hooks/post-commit");
    assert!(started && world.is_on() && its_hook.exists(), "{text}");
    let mut daemon = starts();
    hook("SessionStart", "", &json!({}));
    let mine = json!({"file_path": person.join("mine.txt"), "content": "x\n"});
    let mut ready = String::new();
    support::wait_until("the folder of 0.71.0", LIMIT, || {
        ready = hook("PreToolUse", "Write", &mine);
        ready.contains("ready: ")
    });
    let folder = ready.split("ready: ").nth(1).unwrap();
    let folder = PathBuf::from(folder.split(' ').next().unwrap());
    let commits = |file: &str| {
        fs::write(folder.join(file), "x\n").unwrap();
        git(&folder, &["add", file]);
        let (made, text) = said(world.command("git", &folder).args(["commit", "-m", file]));
        assert!(made, "{text}");
        text
    };
    commits("landed.txt");
    world.lands("0.71.0 to land", "landed.txt");
    daemon.stop();
    let text = commits("waits.txt");
    assert!(text.contains("is on the line"), "{text}");
    assert!(!world.on_main().contains(&"waits.txt".into()));

    fs::remove_file(&program).unwrap();
    fs::copy(support::langspan_executable(), &program).unwrap();
    let text = commits("late.txt");
    assert!(text.contains("not a folder of this LangSpan"), "{text}");
    let late = git(&folder, &["rev-parse", "--short=12", "HEAD"]);
    fs::write(folder.join("draft.txt"), "x\n").unwrap();
    let _daemon = starts();
    world.lands("what waited on the line of 0.71.0", "waits.txt");
    support::wait_until("the hook to go", LIMIT, || !its_hook.exists());

    let old = json!({"file_path": folder.join("more.txt"), "content": "x\n"});
    let refusal = hook("PreToolUse", "Write", &old);
    let land = format!("langspan land {}`", late.trim());
    for part in [&*land, "Not committed: draft.txt."] {
        assert!(refusal.contains(part), "{refusal}");
    }
    let mut ready = String::new();
    support::wait_until("a new folder", LIMIT, || {
        ready = hook("PreToolUse", "Write", &mine);
        ready.contains("ready: ")
    });
    assert!(!ready.contains(folder.to_str().unwrap()), "{ready}");
    let (landed, text) = run(&person, &["land", late.trim()]);
    assert!(landed, "{text}");
    assert!(world.on_main().contains(&"late.txt".into()));
    let doctor = world.doctor();
    assert!(doctor.contains(folder.to_str().unwrap()), "{doctor}");
    assert!(folder.join("draft.txt").exists(), "it stays");
}
