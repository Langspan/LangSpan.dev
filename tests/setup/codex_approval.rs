//! The yes to LangSpan's Codex hooks: asked on its own, tied to the set shown.
use super::{
    Base, Duration, Instant, Path, PathBuf, Process, Stdio, Write, fs, json, support, text,
};
use serde_json::Value;

const NOT_YET: &str = "Codex hasn't approved LangSpan's hooks yet.";
const ACCEPTS: &str = r#"echo '{"id":3,"result":{"status":"ok"}}'"#;

struct Codex {
    base: Base,
    bin: PathBuf,
}

impl Codex {
    fn new(write: &str) -> Self {
        let base = Base::new();
        fs::create_dir(base.home().join(".codex")).unwrap();
        let bin = base.0.join("bin");
        fs::create_dir(&bin).unwrap();
        let home = base.home().to_string_lossy().into_owned();
        let init = base.run(&["setup", "--home", &home, "--yes"], None);
        assert!(init.status.success(), "{}", text(&init));
        let codex = Self { base, bin };
        codex.lists(&codex_rows_for(&codex.base.home(), "untrusted", ""));
        codex.answers(write, "");
        codex
    }

    fn answers(&self, write: &str, list: &str) {
        let script = format!(
            r#"#!/bin/sh
dir=$(dirname "$0")
case "$*" in
  'login status') [ ! -f "$dir/signed-out" ] || {{ echo 'Not logged in' >&2; exit 1; }}; exit 0 ;;
  login) rm "$dir/signed-out"; exit 0 ;;
esac
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$dir/requests"
  case "$line" in
    *'"initialize"'*) echo '{{"id":1,"result":{{}}}}' ;;
    *'"hooks/list"'*) {list} cat "$dir/list.json" ;;
    *'"config/batchWrite"'*) {write} ;;
  esac
done
"#
        );
        self.stand_in("codex", &script);
    }

    fn stand_in(&self, tool: &str, script: &str) {
        let path = self.bin.join(tool);
        support::write_executable(&path, script);
        let first = Process::new(path).stdin(Stdio::null()).output().unwrap();
        assert!(first.status.success(), "{first:?}");
    }

    /// No login service yet, and none that starts: `managed` holds what was asked.
    fn no_login_service(&self) {
        let script = "#!/bin/sh\necho \"$@\" >> \"$(dirname \"$0\")/managed\"\n[ \"$1\" != print ] || echo \"Could not find service \\\"${2##*/}\\\" in domain\"\nexit 1\n";
        for manager in ["launchctl", "systemctl"] {
            support::write_executable(self.bin.join(manager), script);
        }
    }

    fn lists(&self, rows: &Value) {
        fs::write(self.bin.join("list.json"), format!("{rows}\n")).unwrap();
    }

    fn setup(&self, args: &[&str]) -> (bool, String) {
        self.setup_within(60_000, args)
    }

    /// `setup` with at most `ms` for Codex to answer; more than its own limit
    /// changes nothing.
    fn setup_within(&self, ms: u64, args: &[&str]) -> (bool, String) {
        let home = self.base.home().to_string_lossy().into_owned();
        let args = [&["setup", "--home", &home], args].concat();
        let mut command = self.base.command(&args, Some(&self.bin));
        command.env("LANGSPAN_TEST_CODEX_ANSWER_MS", ms.to_string());
        let output = command.output().unwrap();
        (output.status.success(), text(&output))
    }

    fn writes(&self) -> Vec<Value> {
        let path = self.bin.join("requests");
        let requests = fs::read_to_string(&path).unwrap_or_default();
        let _ = fs::remove_file(path);
        requests
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|request| request["method"] == "config/batchWrite")
            .map(|request| request["params"].clone())
            .collect()
    }
}

fn shown_set(shown: &str) -> String {
    let (_, rest) = shown.rsplit_once("This set: ").expect(shown);
    rest.split_whitespace().next().unwrap().to_owned()
}

#[test]
fn only_the_set_that_was_shown_is_approved_and_never_by_yes_alone() {
    let codex = Codex::new(ACCEPTS);
    let source = codex
        .base
        .home()
        .join(".codex/hooks.json")
        .canonicalize()
        .unwrap();
    let mut list = codex_rows_for(&codex.base.home(), "untrusted", "");
    let rows = list["result"]["data"][0]["hooks"].as_array_mut().unwrap();
    let ours: serde_json::Map<_, _> = rows
        .iter()
        .map(|row| {
            let key = row["key"].as_str().unwrap().to_owned();
            (key, json!({"trusted_hash": row["currentHash"]}))
        })
        .collect();
    let mut others = rows.clone();
    for row in &mut others {
        row["key"] = format!("repo:{}", row["key"]).into();
        row["sourcePath"] = codex.base.0.join("repo/.codex/hooks.json").to_str().into();
    }
    let mut elsewhere = rows[0].clone();
    let command = elsewhere["command"].as_str().unwrap().to_owned();
    elsewhere["key"] = "another-program".into();
    elsewhere["command"] = command.replacen("langspan", "other/langspan", 1).into();
    rows.extend(others);
    rows.push(elsewhere);
    rows.push(
        json!({"key": "mine", "currentHash": "sha256:mine", "sourcePath": source,
        "eventName": "stop", "handlerType": "command", "command": "python3 mine.py",
        "enabled": true, "trustStatus": "untrusted"}),
    );
    codex.lists(&list);

    let (ok, shown) = codex.setup(&["--yes"]);
    assert!(ok && shown.contains(NOT_YET), "{shown}");
    assert!(shown.contains("--trust-codex-hooks"), "{shown}");
    assert!(!ours.is_empty());
    assert!(shown.contains("PreToolUse on "), "{shown}");
    assert_eq!(codex.writes(), Vec::<Value>::new(), "{shown}");
    let set = shown_set(&shown);

    let installed = codex.base.home().join(".codex/hooks.json");
    let hooks = fs::read(&installed).unwrap();
    fs::remove_file(&installed).unwrap();
    let before = codex.base.snapshot();
    let (ok, shown) = codex.setup(&["--yes", "--trust-codex-hooks", "0123456789abcdef"]);
    assert!(!ok, "{shown}");
    assert!(shown.contains("nothing was changed or approved"), "{shown}");
    assert!(codex.base.snapshot() == before, "{shown}");
    fs::write(&installed, hooks).unwrap();
    assert_eq!(shown_set(&shown), set);
    assert_eq!(codex.writes(), Vec::<Value>::new(), "{shown}");

    let (ok, shown) = codex.setup(&["--yes", "--trust-codex-hooks", &set]);
    assert!(ok, "{shown}");
    assert!(
        shown.contains("Codex now trusts LangSpan's hooks"),
        "{shown}"
    );
    assert_eq!(
        codex.writes(),
        [json!({"edits": [{"keyPath": "hooks.state", "value": ours,
            "mergeStrategy": "upsert"}], "reloadUserConfig": true})]
    );
}

#[test]
fn hooks_that_change_while_codex_is_asked_are_shown_again_and_not_approved() {
    let codex = Codex::new(ACCEPTS);
    let (_, shown) = codex.setup(&["--yes"]);
    let set = shown_set(&shown);
    let hooks = codex.base.home().join(".codex/hooks.json");
    let changed =
        fs::read_to_string(&hooks)
            .unwrap()
            .replacen("\"timeout\": ", "\"timeout\": 1", 1);
    fs::write(codex.bin.join("changed.json"), changed).unwrap();
    codex.answers(
        ACCEPTS,
        &format!(
            r#"[ ! -f "$dir/approving" ] || cp "$dir/changed.json" '{}';"#,
            hooks.display()
        ),
    );
    fs::write(codex.bin.join("approving"), "").unwrap();
    codex.writes();
    let (ok, shown) = codex.setup(&["--yes", "--trust-codex-hooks", &set]);
    assert!(!ok && shown.contains("nothing was approved"), "{shown}");
    assert_ne!(shown_set(&shown), set, "{shown}");
    assert_eq!(codex.writes(), Vec::<Value>::new());
}

#[test]
fn the_plan_shows_the_hooks_before_anything_is_written_or_asked_of_codex() {
    let base = Base::new();
    fs::create_dir(base.home().join(".codex")).unwrap();
    let bin = base.0.join("bin");
    fs::create_dir(&bin).unwrap();
    support::write_executable(
        bin.join("codex"),
        "#!/bin/sh\necho \"$@\" >> \"$(dirname \"$0\")/requests\"\n",
    );
    let home = base.home().to_string_lossy().into_owned();
    let shown = text(&base.run(&["setup", "--home", &home], Some(&bin)));
    let asked = shown.find("Not run from a terminal").expect(&shown);
    assert!(shown.find(NOT_YET).is_some_and(|at| at < asked), "{shown}");
    let set = shown_set(&shown);
    assert!(
        shown.contains(&format!("add `--trust-codex-hooks {set}`")),
        "{shown}"
    );
    assert!(!bin.join("requests").exists(), "{shown}");
    assert!(!base.home().join(".codex/hooks.json").exists(), "{shown}");
}

#[test]
fn setup_plan_leaves_out_codex_hook_trust_when_only_another_hosts_file_changes() {
    let base = Base::new();
    fs::create_dir(base.home().join(".codex")).unwrap();
    let home = base.home().to_string_lossy().into_owned();
    let bin = base.0.join("bin");
    fs::create_dir(&bin).unwrap();
    support::write_executable(bin.join("codex"), "#!/bin/sh\nexit 0\n");
    let first = base.run(&["setup", "--home", &home, "--yes"], Some(&bin));
    assert!(first.status.success(), "{}", text(&first));
    record_codex_hook_trust(&base.home());
    fs::remove_file(base.home().join(".claude/settings.json")).unwrap();
    let output = base.run(&["setup", "--home", &home], Some(&bin));
    let shown = text(&output);
    assert!(output.status.success(), "{shown}");
    let codex_hooks = base.home().join(".codex/hooks.json");
    assert!(
        shown.contains(&format!("{} already matches", codex_hooks.display())),
        "{shown}"
    );
    assert!(
        shown.contains("Not run from a terminal and no --yes"),
        "{shown}"
    );
    assert!(!shown.contains("hasn't approved"), "{shown}");
}

#[test]
fn a_codex_that_refuses_the_approval_is_named_and_asked_about_again() {
    let codex = Codex::new(r#"echo '{"id":3,"error":{"message":"read-only"}}'"#);
    let (_, shown) = codex.setup(&[]);
    let (ok, shown) = codex.setup(&["--yes", "--trust-codex-hooks", &shown_set(&shown)]);
    assert!(!ok, "{shown}");
    assert!(shown.contains("Codex did not take the approval"), "{shown}");
    assert!(shown.contains("review them with /hooks"), "{shown}");
    assert!(
        shown.contains("LangSpan is set up, except that Codex has not approved"),
        "{shown}"
    );
    let (ok, shown) = codex.setup(&[]);
    assert!(ok && shown.contains(NOT_YET), "{shown}");
}

#[test]
fn setup_has_nothing_to_ask_when_codex_waits_for_no_review() {
    let codex = Codex::new(ACCEPTS);
    let home = codex.base.home();
    let none = json!({"id": 2, "result": {"data": [
        {"cwd": home.canonicalize().unwrap(), "errors": [], "hooks": []}]}});
    for (list, note) in [
        (none, "no LangSpan hooks waiting for approval"),
        (
            codex_rows_for(&home, "trusted", "v2-"),
            "Codex already trusts LangSpan's hooks",
        ),
    ] {
        codex.lists(&list);
        let (ok, shown) = codex.setup(&["--yes"]);
        assert!(ok && shown.contains(note), "{shown}");
        assert!(
            shown.contains("Already set up; nothing to change."),
            "{shown}"
        );
        assert!(!shown.contains(NOT_YET), "{shown}");
    }
    support::write_executable(codex.bin.join("codex"), "#!/bin/sh\nexec sleep 30\n");
    let started = Instant::now();
    let (ok, shown) = codex.setup_within(1_000, &["--yes"]);
    assert!(started.elapsed() < Duration::from_secs(25));
    assert!(ok && shown.contains("Codex did not answer"), "{shown}");
    assert!(shown.contains("/hooks"), "{shown}");
}

fn on_terminal(codex: &Codex, args: &[&str], steps: &[(&str, &str)]) -> String {
    in_shell(codex, "\"$@\"; echo \"status $?\"", args, steps)
}

fn in_shell(codex: &Codex, script: &str, args: &[&str], steps: &[(&str, &str)]) -> String {
    let home = codex.base.home();
    let mut command = super::guide::inline_terminal(&home, &codex.base.0, "/bin/sh", "xterm");
    let path = std::env::var("PATH").unwrap();
    command
        .env("PATH", format!("{}:{path}", codex.bin.display()))
        .args(["-c", script, "sh"])
        .arg(env!("CARGO_BIN_EXE_langspan"))
        .args(args);
    super::guide::drive_inline(command, 60, steps)
}

#[test]
fn on_a_terminal_only_an_answer_about_the_hooks_approves_them() {
    let codex = Codex::new(ACCEPTS);
    const ASKS: &str = "Choose 1 to 2: ";
    let home = codex.base.home().to_string_lossy().into_owned();
    let setup = ["setup", "--home", &home, "--yes"];
    for answer in ["\n", "2\n", "y\n", "\u{4}"] {
        let shown = on_terminal(&codex, &setup, &[(ASKS, answer)]);
        assert!(shown.contains("status 0"), "{answer:?}\n{shown}");
        assert_eq!(codex.writes(), Vec::<Value>::new(), "{answer:?}\n{shown}");
    }
    let shown = in_shell(
        &codex,
        "\"$@\" > shown; echo done",
        &setup,
        &[("done", "1\n")],
    );
    assert!(!shown.contains("Choose"), "{shown}");
    assert_eq!(codex.writes(), Vec::<Value>::new(), "{shown}");
    let shown = on_terminal(&codex, &["setup", "--home", &home], &[(ASKS, "1\n")]);
    assert!(
        shown.contains("Codex now trusts LangSpan's hooks"),
        "{shown}"
    );
    assert_eq!(codex.writes().len(), 1);
}

#[test]
fn swarm_start_offers_the_approval_and_starts_nothing_without_it() {
    let codex = Codex::new(ACCEPTS);
    support::git(&codex.base.0, &["init", "-q"]);
    codex.stand_in("tmux", "#!/bin/sh\necho 'tmux 3.5a'\n");
    codex.no_login_service();
    let root = codex.base.0.canonicalize().unwrap();
    let mut list = codex_rows_for(&codex.base.home(), "untrusted", "");
    lists_in(&mut list, &root);
    codex.lists(&list);
    let start = ["swarm", "start", "--lead", "codex"];

    let piped = Process::new("/bin/sh")
        .args(["-c", "\"$@\" < /dev/null", "sh"])
        .arg(env!("CARGO_BIN_EXE_langspan"))
        .args(start)
        .env_clear()
        .env("HOME", codex.base.home())
        .env("PATH", format!("{}:/usr/bin:/bin", codex.bin.display()))
        .current_dir(&root)
        .output()
        .unwrap();
    let shown = text(&piped);
    assert!(shown.contains("No swarm was started."), "{shown}");
    assert!(
        !piped.status.success() && shown.contains(NOT_YET),
        "{shown}"
    );
    let set = shown_set(&shown);
    assert!(
        shown.contains(&format!("--trust-codex-hooks {set}")),
        "{shown}"
    );
    assert_eq!(codex.writes(), Vec::<Value>::new());

    let steps = [
        ("1. Yes, approve and start", "1\n"),
        ("1. I've done it, check again", "2\n"),
    ];
    let shown = on_terminal(&codex, &start, &steps);
    assert!(shown.contains("2. Don't start"), "{shown}");
    let (list, _) = shown.split_once("1. Yes, approve and start").unwrap();
    assert!(
        list.contains("what setup writes and starts:") && list.contains("at every login"),
        "{shown}"
    );
    assert!(shown.contains("No swarm was started."), "{shown}");
    assert!(shown.contains("status 1"), "{shown}");
    assert_eq!(codex.writes().len(), 1);
}

#[test]
fn a_hook_codex_reads_otherwise_than_shown_is_named_and_nothing_is_approved() {
    let codex = Codex::new(ACCEPTS);
    let (_, shown) = codex.setup(&[]);
    let mut list = codex_rows_for(&codex.base.home(), "untrusted", "");
    let rows = list["result"]["data"][0]["hooks"].as_array_mut().unwrap();
    let event = rows[1]["eventName"].as_str().unwrap().to_owned();
    rows[1]["currentHash"] = "sha256:other".into();
    codex.lists(&list);
    let (ok, shown) = codex.setup(&["--yes", "--trust-codex-hooks", &shown_set(&shown)]);
    assert!(!ok, "{shown}");
    assert!(
        shown.contains(&format!("nothing was approved: {event}.")),
        "{shown}"
    );
    assert_eq!(codex.writes(), Vec::<Value>::new());
}

#[test]
fn an_approval_without_codex_on_path_changes_nothing_and_fails() {
    let base = Base::new();
    let home = base.home().to_string_lossy().into_owned();
    let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .args(["setup", "--yes", "--home", &home])
        .args(["--trust-codex-hooks", "0123456789abcdef"])
        .env_clear()
        .env("LANGSPAN_TEST_TOOL_DIRS", "")
        .env("HOME", base.home())
        .env("PATH", "/usr/bin:/bin")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        text(&output).contains("codex is not on PATH"),
        "{}",
        text(&output)
    );
    assert!(!base.home().join(".codex/hooks.json").exists());
}

#[test]
fn one_check_gives_everything_missing_and_changes_nothing() {
    let codex = Codex::new(ACCEPTS);
    let home = codex.base.home();
    let mut list = codex_rows_for(&home, "untrusted", "");
    let root = codex.base.0.join("new project");
    fs::create_dir(&root).unwrap();
    let root = root.canonicalize().unwrap();
    codex.no_login_service();
    let installed_since = codex.base.0.join("brew");
    fs::create_dir(&installed_since).unwrap();
    codex.stand_in("../brew/tmux", "#!/bin/sh\necho 'tmux 3.5a'\n");
    fs::remove_file(home.join(".codex/hooks.json")).unwrap();
    let _ = codex.writes();
    let run = |line: &str| {
        Process::new("/bin/sh")
            .args(["-c", line, env!("CARGO_BIN_EXE_langspan")])
            .env_clear()
            .env("HOME", &home)
            .env("PATH", format!("{}:/usr/bin:/bin", codex.bin.display()))
            .env("LANGSPAN_TEST_TOOL_DIRS", &installed_since)
            .current_dir(&root)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };
    let check = || {
        let before = codex.base.snapshot();
        let found = run("\"$0\" swarm check --lead codex --json");
        let mut after = codex.base.snapshot();
        let coordinators = home.join(".local/state");
        after.retain(|file| !before.contains(file) && !file.0.starts_with(&coordinators));
        let changed: Vec<_> = after.into_iter().map(|(path, _)| path).collect();
        assert_eq!(changed, Vec::<PathBuf>::new());
        assert!(!codex.bin.join("requests").exists(), "check started Codex");
        serde_json::from_slice::<Value>(&found.stdout)
            .unwrap_or_else(|_| panic!("{}", text(&found)))
    };
    let found = check();
    assert_eq!(found["ready"], false, "{found}");
    let [git, need] = &found["missing"].as_array().unwrap()[..] else {
        panic!("{found}")
    };
    assert_eq!(git["command"], "git init");
    assert_eq!(
        (&need["tool"], &need["after_yes"]),
        (&json!("codex"), &json!(true))
    );
    let shown = need["show"].as_str().unwrap();
    assert!(
        shown.contains(NOT_YET) && shown.contains("at every login"),
        "{shown}"
    );
    let command = need["command"].as_str().unwrap();
    assert!(command.ends_with(&shown_set(shown)), "{command}");
    for own in [command, found["start"].as_str().unwrap()] {
        assert!(own.contains(env!("CARGO_BIN_EXE_langspan")), "{own}");
    }

    lists_in(&mut list, &root);
    codex.lists(&list);
    let home_option = format!(" --home '{}'", home.display());
    let done = run(&format!("git init -q && {command}{home_option}"));
    assert!(done.status.success(), "{}", text(&done));
    assert_eq!(codex.writes().len(), 1, "{}", text(&done));
    record_codex_hook_trust(&home);
    assert_eq!(check()["ready"], true);

    let stale = command.replace(&shown_set(shown), "0123456789abcdef");
    let refused = run(&format!("{stale}{home_option}"));
    assert!(!refused.status.success(), "{}", text(&refused));
    assert!(text(&refused).contains("names another set of hooks"));

    let config = home.join(".codex/config.toml");
    let approved = fs::read_to_string(&config).unwrap();
    let one_off = approved.replacen("trusted_hash", "enabled = false\ntrusted_hash", 1);
    let all_off = format!("[features]\nhooks = false\n{approved}");
    for off in [one_off, all_off] {
        fs::write(&config, off).unwrap();
        let found = check();
        assert_eq!(found["ready"], false, "{found}");
        let why = found["missing"][0]["missing"].as_str().unwrap();
        assert!(why.contains("turn them on"), "{why}");
    }
}

#[test]
fn a_signed_out_codex_is_found_before_the_start_and_waited_for() {
    let codex = Codex::new(ACCEPTS);
    let home = codex.base.home();
    let root = codex.base.0.canonicalize().unwrap();
    support::git(&root, &["init", "-q"]);
    codex.stand_in("tmux", "#!/bin/sh\necho 'tmux 3.5a'\n");
    record_codex_hook_trust(&home);
    let signed_out = codex.bin.join("signed-out");
    fs::write(&signed_out, "").unwrap();
    let check = |more: &str| {
        let line = format!("\"$0\" swarm check --lead codex --json{more}");
        let mut command = Process::new("/bin/sh");
        command
            .args(["-c", &line, env!("CARGO_BIN_EXE_langspan")])
            .env_clear()
            .env("HOME", &home)
            .env("PATH", format!("{}:/usr/bin:/bin", codex.bin.display()))
            .current_dir(&root)
            .stdin(Stdio::null())
            .stdout(Stdio::piped());
        command
    };
    let found = |output: std::process::Output| {
        serde_json::from_slice::<Value>(&output.stdout).unwrap_or_else(|_| panic!("{output:?}"))
    };
    let first = found(check("").output().unwrap());
    let [need] = &first["missing"].as_array().unwrap()[..] else {
        panic!("{first}")
    };
    assert_eq!(
        (&need["tool"], &need["missing"], &need["after_yes"]),
        (
            &json!("codex"),
            &json!("Codex is not signed in."),
            &json!(false)
        )
    );
    assert_eq!(need["open"], need["command"], "it opens the browser itself");

    let waiting = check(" --wait").spawn().unwrap();
    let sign_in = Process::new("/bin/sh")
        .args(["-c", need["open"].as_str().unwrap()])
        .stdin(Stdio::null())
        .status();
    assert!(sign_in.unwrap().success());
    assert!(!signed_out.exists());
    let after = found(waiting.wait_with_output().unwrap());
    assert_eq!(after["ready"], true, "{after}");

    fs::write(&signed_out, "").unwrap();
    let config = home.join(".codex/config.toml");
    let own = fs::read_to_string(&config).unwrap();
    fs::write(&config, format!("model_provider = \"mine\"\n{own}")).unwrap();
    let another = found(check("").output().unwrap());
    assert_eq!(another["ready"], true, "{another}");

    let profile = "[profiles.work]\nmodel_provider = \"mine\"\n";
    fs::write(&config, format!("profile = \"work\"\n{own}\n{profile}")).unwrap();
    let another = found(check("").output().unwrap());
    assert_eq!(another["ready"], true, "a profile's provider: {another}");
}

#[test]
fn a_wait_for_a_sign_in_does_not_ask_the_signed_in_tools_again() {
    let codex = Codex::new(ACCEPTS);
    let root = codex.base.0.canonicalize().unwrap();
    support::git(&root, &["init", "-q"]);
    codex.stand_in("tmux", "#!/bin/sh\necho 'tmux 3.5a'\n");
    codex.stand_in(
        "claude",
        "#!/bin/sh\n[ \"$1\" != auth ] || echo asked >> \"$(dirname \"$0\")/claude-asked\"\n",
    );
    codex.stand_in(
        "codex",
        "#!/bin/sh\n[ \"$1\" = login ] || exit 0\ncd \"$(dirname \"$0\")\"\necho asked >> codex-asked\n[ $(wc -l < codex-asked) -gt 1 ] || echo 'Not logged in'\n",
    );
    codex.no_login_service();
    let line = "\"$0\" swarm check --lead claude-code --with codex --json --wait";
    let out = Process::new("/bin/sh")
        .args(["-c", line, env!("CARGO_BIN_EXE_langspan")])
        .env_clear()
        .env("HOME", codex.base.home())
        .env("PATH", format!("{}:/usr/bin:/bin", codex.bin.display()))
        .env("LANGSPAN_TEST_TOOL_DIRS", "")
        .current_dir(&root)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let asked = |tool: &str| {
        let path = codex.bin.join(format!("{tool}-asked"));
        fs::read_to_string(path).unwrap_or_default().lines().count()
    };
    assert_eq!((asked("codex"), asked("claude")), (2, 1), "{out:?}");
}

#[test]
fn the_yes_names_everything_setup_then_writes_and_starts() {
    let codex = Codex::new(ACCEPTS);
    let home = codex.base.home();
    let clean = Base::new();
    fs::remove_dir_all(&home).unwrap();
    fs::rename(clean.home(), &home).unwrap();
    fs::create_dir(home.join(".codex")).unwrap();
    support::git(&codex.base.0, &["init", "-q"]);
    codex.stand_in("tmux", "#!/bin/sh\necho 'tmux 3.5a'\n");
    codex.no_login_service();
    let run = |line: &str| {
        Process::new("/bin/sh")
            .args(["-c", line, env!("CARGO_BIN_EXE_langspan")])
            .env_clear()
            .env("HOME", &home)
            .env("PATH", format!("{}:/usr/bin:/bin", codex.bin.display()))
            .current_dir(&codex.base.0)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };
    let unreadable = home.join(".codex/AGENTS.md");
    fs::create_dir(&unreadable).unwrap();
    let unnamed = run("\"$0\" swarm check --lead codex --json");
    assert!(!unnamed.status.success(), "{}", text(&unnamed));
    assert!(!text(&unnamed).contains("--trust-codex-hooks"));
    fs::remove_dir(&unreadable).unwrap();
    let before = codex.base.snapshot();
    let found = run("\"$0\" swarm check --lead codex --json");
    let found: Value =
        serde_json::from_slice(&found.stdout).unwrap_or_else(|_| panic!("{}", text(&found)));
    let need = &found["missing"][0];
    let shown = need["show"].as_str().unwrap().to_owned();
    fs::remove_file(codex.bin.join("managed")).unwrap();
    let done = text(&run(need["command"].as_str().unwrap()));

    let mut written = codex.base.snapshot();
    written.retain(|file| !before.contains(file) && file.0.is_file());
    assert!(written.len() > 4, "{written:?}\n{done}");
    let own_data = home.join(".local/state/langspan");
    assert!(shown.contains(&format!("its own data in {}", own_data.display())));
    for (file, _) in written.iter().filter(|file| !file.0.starts_with(&own_data)) {
        let named = shown.lines().any(|line| {
            line.contains(file.to_str().unwrap())
                && (line.contains(" It gets ") || line.contains(" and start it"))
        });
        assert!(named, "{} is not in:\n{shown}\n{done}", file.display());
    }
    let managed = fs::read_to_string(codex.bin.join("managed")).unwrap();
    assert!(
        managed.lines().any(|call| !call.starts_with("print")),
        "{managed}"
    );
    assert!(
        shown.contains("so the coordinator runs at every login"),
        "{shown}"
    );
    assert!(shown.contains("they run the automatic check"), "{shown}");
}

#[test]
fn uninstall_says_that_codex_keeps_the_approval() {
    let base = Base::new();
    fs::create_dir(base.home().join(".codex")).unwrap();
    let home = base.home().to_string_lossy().into_owned();
    base.run(&["setup", "--home", &home, "--yes"], None);
    record_codex_hook_trust(&base.home());
    let removed = base.run(
        &["uninstall", "--hosts", "codex", "--home", &home, "--apply"],
        None,
    );
    let shown = text(&removed);
    assert!(removed.status.success(), "{shown}");
    assert!(shown.contains("needs no new yes"), "{shown}");
}

#[test]
fn setup_keeps_its_own_hooks_and_server_beside_the_plugin() {
    let base = Base::new();
    let home = base.home().to_string_lossy().into_owned();
    let claude = base.home().join(".claude/settings.json");
    fs::write(&claude, r#"{"enabledPlugins":{"langspan@langspan":true}}"#).unwrap();
    for _ in 0..2 {
        let done = base.run(&["setup", "--home", &home, "--yes"], None);
        assert!(done.status.success(), "{}", text(&done));
        let hooks = fs::read_to_string(&claude).unwrap();
        let exe = Path::new(env!("CARGO_BIN_EXE_langspan"))
            .canonicalize()
            .unwrap();
        assert!(hooks.contains(exe.to_str().unwrap()), "{hooks}");
        let mcp = fs::read_to_string(base.home().join(".claude.json")).unwrap();
        assert!(mcp.contains("langspan"), "{mcp}");
    }
}

fn lists_in(list: &mut Value, cwd: &Path) {
    let data = list["result"]["data"].as_array_mut().unwrap();
    let mut there = data[0].clone();
    there["cwd"] = cwd.to_str().into();
    data.push(there);
}

fn codex_hash(event: &str, group: &Value, hook: &Value) -> String {
    use sha2::{Digest, Sha256};
    let mut handler = hook.clone();
    handler["async"] = false.into();
    let mut identity = group.clone();
    identity["hooks"] = json!([handler]);
    identity["event_name"] = event.into();
    identity.sort_all_objects();
    let hash: String = Sha256::digest(identity.to_string())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("sha256:{hash}")
}

fn record_codex_hook_trust(home: &Path) {
    let mut config = fs::OpenOptions::new()
        .append(true)
        .open(home.join(".codex/config.toml"))
        .unwrap();
    let listed = codex_rows_for(home, "untrusted", "");
    for row in listed["result"]["data"][0]["hooks"].as_array().unwrap() {
        writeln!(
            config,
            "\n[hooks.state.{}]\ntrusted_hash = {}",
            row["key"], row["currentHash"]
        )
        .unwrap();
    }
}

fn codex_event_key(event: &str) -> String {
    let mut key = String::new();
    for ch in event.chars() {
        if ch.is_ascii_uppercase() && !key.is_empty() {
            key.push('_');
        }
        key.push(ch.to_ascii_lowercase());
    }
    key
}

fn codex_rows_for(home: &Path, trust_status: &str, hash_prefix: &str) -> serde_json::Value {
    let hooks_file = home.join(".codex/hooks.json");
    let installed: serde_json::Value =
        serde_json::from_slice(&fs::read(&hooks_file).unwrap()).unwrap();
    let source = hooks_file.canonicalize().unwrap();
    let mut rows = Vec::new();
    for (event, groups) in installed["hooks"].as_object().unwrap() {
        let event_key = codex_event_key(event);
        for (g, group) in groups.as_array().unwrap().iter().enumerate() {
            for (h, hook) in group["hooks"].as_array().unwrap().iter().enumerate() {
                let command = hook["command"].as_str().unwrap();
                let key = format!("{}:{event_key}:{g}:{h}", source.display());
                let hash = match hash_prefix {
                    "" => codex_hash(&event_key, group, hook),
                    other => format!("sha256:{other}{event_key}{g}{h}"),
                };
                rows.push(json!({
                    "key": key,
                    "currentHash": hash,
                    "sourcePath": source,
                    "eventName": event,
                    "matcher": group.get("matcher"),
                    "handlerType": "command",
                    "command": command,
                    "enabled": true,
                    "trustStatus": trust_status,
                }));
            }
        }
    }
    let cwd = home.canonicalize().unwrap();
    json!({"id": 2, "result": {"data": [{"cwd": cwd, "errors": [], "hooks": rows}]}})
}
