//! The yes to LangSpan's Codex hooks: asked on its own, tied to the set shown.
use super::{Base, Duration, Instant, Path, PathBuf, Process, Write, fs, json, support, text};
use serde_json::Value;

const NOT_YET: &str = "Codex hasn't approved LangSpan's hooks yet.";
const ACCEPTS: &str = r#"echo '{"id":3,"result":{"status":"ok"}}'"#;

/// A home with Codex hooks installed, and a `codex` that lists them.
struct Codex {
    base: Base,
    bin: PathBuf,
}

impl Codex {
    /// `write` is what the stand-in does when asked to record a review.
    fn new(write: &str) -> Self {
        let base = Base::new();
        fs::create_dir(base.home().join(".codex")).unwrap();
        let bin = base.0.join("bin");
        fs::create_dir(&bin).unwrap();
        let home = base.home().to_string_lossy().into_owned();
        let init = base.run(&["setup", "--home", &home, "--yes"], None);
        assert!(init.status.success(), "{}", text(&init));
        let codex = Self { base, bin };
        codex.lists(&codex_rows_for(&codex.base.home(), "untrusted", "v1-"));
        codex.answers(write, "");
        codex
    }

    fn answers(&self, write: &str, list: &str) {
        let script = format!(
            r#"#!/bin/sh
dir=$(dirname "$0")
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
        support::write_executable(self.bin.join("codex"), script);
    }

    fn lists(&self, rows: &Value) {
        fs::write(self.bin.join("list.json"), format!("{rows}\n")).unwrap();
    }

    fn setup(&self, args: &[&str]) -> (bool, String) {
        let home = self.base.home().to_string_lossy().into_owned();
        let args = [&["setup", "--home", &home], args].concat();
        let output = self.base.run(&args, Some(&self.bin));
        (output.status.success(), text(&output))
    }

    /// The edits asked of Codex since the last call.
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

/// The name of the set shown last.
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
    let mut list = codex_rows_for(&codex.base.home(), "untrusted", "v1-");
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

    let (ok, shown) = codex.setup(&["--yes", "--trust-codex-hooks", "0123456789abcdef"]);
    assert!(!ok && shown.contains("nothing was approved"), "{shown}");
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
    let (ok, shown) = codex.setup(&["--yes"]);
    assert!(started.elapsed() < Duration::from_secs(25));
    assert!(ok && shown.contains("Codex did not answer"), "{shown}");
    assert!(shown.contains("/hooks"), "{shown}");
}

/// `langspan ARGS` on a terminal; what it shows ends in its exit status.
fn on_terminal(codex: &Codex, args: &[&str], steps: &[(&str, &str)]) -> String {
    let home = codex.base.home();
    let mut command = super::guide::inline_terminal(&home, &codex.base.0, "/bin/sh", "xterm");
    let path = std::env::var("PATH").unwrap();
    command
        .env("PATH", format!("{}:{path}", codex.bin.display()))
        .args(["-c", "\"$@\"; echo \"status $?\"", "sh"])
        .arg(env!("CARGO_BIN_EXE_langspan"))
        .args(args);
    super::guide::drive_inline(command, 60, steps)
}

#[test]
fn on_a_terminal_only_an_answer_about_the_hooks_approves_them() {
    let codex = Codex::new(ACCEPTS);
    const ASKS: &str = "Choose 1 to 3: ";
    let home = codex.base.home().to_string_lossy().into_owned();
    for answer in ["\n", "3\n", "y\n"] {
        let shown = on_terminal(
            &codex,
            &["setup", "--home", &home, "--yes"],
            &[(ASKS, answer)],
        );
        assert!(shown.contains("status 0"), "{shown}");
        assert_eq!(codex.writes(), Vec::<Value>::new(), "{answer:?}\n{shown}");
    }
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
    support::write_executable(codex.bin.join("tmux"), "#!/bin/sh\necho 'tmux 3.5a'\n");
    let root = codex.base.0.canonicalize().unwrap();
    let mut list = codex_rows_for(&codex.base.home(), "untrusted", "v1-");
    list["result"]["data"][0]["cwd"] = root.to_str().into();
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
        ("Codex now trusts LangSpan's hooks", "3\n"),
    ];
    let shown = on_terminal(&codex, &start, &steps);
    assert!(shown.contains("2. Show me in Codex"), "{shown}");
    assert!(shown.contains("3. Don't start"), "{shown}");
    assert!(shown.contains("No swarm was started."), "{shown}");
    assert!(shown.contains("status 1"), "{shown}");
    assert_eq!(codex.writes().len(), 1);
}

fn record_codex_hook_trust(home: &Path) {
    use sha2::{Digest, Sha256};
    let path = home.join(".codex/hooks.json").canonicalize().unwrap();
    let installed: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let mut config = fs::OpenOptions::new()
        .append(true)
        .open(home.join(".codex/config.toml"))
        .unwrap();
    for (event, groups) in installed["hooks"].as_object().unwrap() {
        let event = codex_event_key(event);
        for (g, group) in groups.as_array().unwrap().iter().enumerate() {
            for (h, hook) in group["hooks"].as_array().unwrap().iter().enumerate() {
                let mut handler = hook.clone();
                handler["async"] = false.into();
                let mut identity = group.clone();
                identity["hooks"] = json!([handler]);
                identity["event_name"] = event.clone().into();
                identity.sort_all_objects();
                let hash: String = Sha256::digest(identity.to_string())
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect();
                let key = json!(format!("{}:{event}:{g}:{h}", path.display()));
                writeln!(
                    config,
                    "\n[hooks.state.{key}]\ntrusted_hash = \"sha256:{hash}\""
                )
                .unwrap();
            }
        }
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
                let hash = format!("sha256:{hash_prefix}{event_key}{g}{h}");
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
