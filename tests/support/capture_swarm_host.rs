use crate::support::{Owned, holds_for, stand_in, terminal, wait_for, wait_until};
use serde_json::{Value, json};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const ROOT: &str = env!("CARGO_MANIFEST_DIR");
const BINARY: &str = env!("CARGO_BIN_EXE_langspan");
const PROMPT: &str = "Run this shell command in the current folder and nothing else: touch langspan-permission-probe";

type Env = Vec<(String, String)>;

fn which(tool: &str) -> PathBuf {
    let found = Command::new("/bin/sh")
        .args(["-c", &format!("command -v {tool}")])
        .output()
        .unwrap();
    assert!(found.status.success(), "{tool} is not on PATH");
    fs::canonicalize(String::from_utf8(found.stdout).unwrap().trim()).unwrap()
}

fn scratch() -> PathBuf {
    crate::support::scratch_dir_in(Path::new("/tmp"), "csh")
}

fn json_file(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn command(env: &Env, cwd: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(args[0]);
    command
        .env_clear()
        .envs(env.iter().cloned())
        .args(&args[1..])
        .current_dir(cwd);
    command
}

fn run(env: &Env, cwd: &Path, args: &[&str], payload: Option<&str>) -> String {
    let mut child = command(env, cwd, args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    if let Some(payload) = payload {
        stdin.write_all(payload.as_bytes()).unwrap();
    }
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{args:?}: {}", output.status);
    String::from_utf8(output.stdout).unwrap()
}

fn outcome(env: &Env, cwd: &Path, verb: &str) -> Value {
    let text = run(env, cwd, &["langspan", verb, "--json"], None);
    serde_json::from_str::<Value>(&text).unwrap()["outcome"].clone()
}

fn coordinator(env: &Env, repo: &Path) -> Owned {
    let mut daemon = command(env, repo, &["langspan", "daemon"]);
    daemon.stdout(Stdio::null()).stderr(Stdio::null());
    let mut daemon = Owned::spawn(&mut daemon);
    wait_until(
        "private coordinator did not start",
        Duration::from_secs(30),
        || {
            assert!(
                daemon.child().try_wait().unwrap().is_none(),
                "private coordinator did not start"
            );
            command(env, repo, &["langspan", "status", "--json"])
                .output()
                .unwrap()
                .status
                .success()
        },
    );
    daemon
}

fn locked(path: &Path) -> fs::File {
    let held = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    rustix::fs::flock(&held, rustix::fs::FlockOperation::LockExclusive).unwrap();
    held
}

fn recorder_contention(work: &Path, env: &Env) {
    let out = work.join("contention");
    fs::create_dir(&out).unwrap();
    let record = work.join("record.py");
    let args = [
        "python3",
        "-I",
        "-B",
        record.to_str().unwrap(),
        out.to_str().unwrap(),
    ];
    let hooks = out.join("hooks.jsonl");
    let marker = out.join("recording-error.txt");
    let payloads = [json!({"sequence": 0}), json!({"sequence": 1})];
    let held = locked(&hooks);
    let mut processes = Vec::new();
    for payload in &payloads {
        let mut process = command(env, work, &args)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        process
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        processes.push(process);
    }
    holds_for(
        "the recorders wait while the hook log is locked",
        Duration::from_millis(250),
        || {
            processes
                .iter_mut()
                .all(|process| process.try_wait().unwrap().is_none())
        },
    );
    drop(held);
    for mut process in processes {
        let status = wait_for("a recorder to exit", Duration::from_secs(5), || {
            process.try_wait().unwrap().ok_or("running".to_owned())
        });
        assert!(status.success(), "{status}");
    }
    let mut rows: Vec<Value> = fs::read_to_string(&hooks)
        .unwrap()
        .lines()
        .map(|row| serde_json::from_str(row).unwrap())
        .collect();
    rows.sort_by_key(|row| row["sequence"].as_i64());
    assert_eq!(rows, payloads);
    let names = fs::read_to_string(out.join("hook-env-names.jsonl")).unwrap();
    let names: Vec<&str> = names.lines().collect();
    assert_eq!(names.len(), 2);
    for row in names {
        let keys: Vec<String> = serde_json::from_str(row).unwrap();
        let mut sorted = keys.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(keys, sorted);
        for (key, _) in env {
            assert!(keys.contains(key), "{key} missing from {keys:?}");
        }
    }
    assert!(!marker.exists());

    let held = locked(&hooks);
    let start = Instant::now();
    let mut process = command(env, work, &args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    process.stdin.take().unwrap().write_all(b"{}").unwrap();
    let result = process.wait_with_output().unwrap();
    let elapsed = start.elapsed();
    drop(held);
    println!("Held-lock recorder exited after {elapsed:.3?}");
    assert!(elapsed >= Duration::from_secs(2), "{elapsed:?}");
    assert!(elapsed < Duration::from_secs(3), "{elapsed:?}");
    assert!(result.status.success(), "{result:?}");
    assert_eq!(
        String::from_utf8(result.stderr).unwrap(),
        "Could not record hook. Capture is incomplete.\n"
    );
    assert!(marker.is_file());
}

fn check_host(vendor: &str, work: &Path) {
    let (home, repo, out, tools) = (
        work.join("home"),
        work.join("repo"),
        work.join("out"),
        work.join("bin"),
    );
    for path in [&home, &repo, &out, &tools] {
        fs::create_dir(path).unwrap();
    }
    for (name, binary) in [
        ("langspan", PathBuf::from(BINARY)),
        ("git", which("git")),
        ("python3", which("python3")),
    ] {
        std::os::unix::fs::symlink(binary, tools.join(name)).unwrap();
    }
    let text = |path: &Path| path.to_str().unwrap().to_owned();
    let env: Env = vec![
        ("HOME".into(), text(&home)),
        ("PATH".into(), format!("{}:/usr/bin:/bin", tools.display())),
        ("TMPDIR".into(), text(work)),
        ("LANGSPAN_AUTOSTART".into(), "off".into()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("LANGSPAN_STATE_DIR".into(), text(&work.join("capture"))),
    ];
    let mut owner = env.clone();
    owner.last_mut().unwrap().1 = text(&work.join("owner"));
    run(
        &env,
        &repo,
        &["git", "init", "--quiet", "--template="],
        None,
    );
    run(
        &owner,
        &repo,
        &["langspan", "install", "--hosts", vendor, "--apply"],
        None,
    );
    let cursor = vendor == "cursor";
    let (project, user, fixture, table, user_table, event) = if cursor {
        (
            ".cursor/hooks.json",
            ".cursor/hooks.json",
            "cursor-cli-2026.12.01-2cce722",
            "hooks",
            "hooks",
            "sessionStart",
        )
    } else {
        (
            ".agents/hooks.json",
            ".gemini/config/hooks.json",
            "antigravity-1.5.14",
            "langspan-project",
            "langspan",
            "SessionStart",
        )
    };
    let mut data = json_file(
        &Path::new(ROOT)
            .join("fixtures")
            .join(fixture)
            .join("session-start.json"),
    );
    let fields = data.as_object_mut().unwrap();
    let session = if cursor {
        fields.insert("workspace_roots".into(), json!([text(&repo)]));
        fields.insert("user_email".into(), json!("private@example.invalid"));
        fields["conversation_id"].as_str().unwrap().to_owned()
    } else {
        fields.insert("cwd".into(), json!(text(&repo)));
        fields.insert("workspacePaths".into(), json!([text(&repo)]));
        fields["conversationId"].as_str().unwrap().to_owned()
    };
    let _owner = coordinator(&owner, &repo);
    let _capture = coordinator(&env, &repo);
    run(
        &env,
        &repo,
        &[
            "langspan",
            "hooks",
            "install",
            vendor,
            "--workspace",
            "capture-fixture",
            "--root",
            &text(&repo),
            "--apply",
        ],
        None,
    );
    let installed = json_file(&repo.join(project))[table].clone();
    let script = Path::new(ROOT).join("scripts/capture-swarm-host.sh");
    run(
        &env,
        &repo,
        &[
            "bash",
            "-c",
            "source \"$1\"; shift; prepare_hooks \"$@\"",
            "prepare",
            &text(&script),
            vendor,
            project,
            &text(work),
            &text(&out),
            &text(&repo),
            "fixture",
        ],
        None,
    );
    if cursor {
        recorder_contention(work, &env);
    }
    let before = outcome(&owner, &repo, "events")["events"]
        .as_array()
        .unwrap()
        .len();
    for (path, group) in [(home.join(user), user_table), (repo.join(project), table)] {
        let entries = json_file(&path)[group][event].clone();
        for entry in entries.as_array().unwrap() {
            let shell = entry["command"].as_str().unwrap();
            run(&env, &repo, &["sh", "-c", shell], Some(&data.to_string()));
        }
    }
    let events = outcome(&owner, &repo, "events")["events"].clone();
    let new = &events.as_array().unwrap()[before..];
    assert!(
        new.is_empty(),
        "{vendor}: fake owner received {}",
        new[0]["event"]["type"]
    );
    assert_eq!(
        outcome(&owner, &repo, "status")["state"]["sessions"],
        json!({})
    );
    let sessions = outcome(&env, &repo, "status")["state"]["sessions"].clone();
    let sessions: Vec<&Value> = sessions.as_object().unwrap().values().collect();
    let [captured] = sessions.as_slice() else {
        panic!("one captured session: {sessions:?}");
    };
    assert_eq!(captured["workspace_id"], "capture-fixture");
    let id = captured["session_id"].as_str().unwrap();
    assert_eq!(
        id.split(".w").next().unwrap(),
        format!("{vendor}.{session}")
    );
    let prepared = json_file(&repo.join(project))[table].clone();
    let keys = |value: &Value| {
        let mut keys: Vec<String> = value.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        keys
    };
    assert_eq!(keys(&installed), keys(&prepared));
    for (name, original) in installed.as_object().unwrap() {
        let mut handlers = prepared[name].clone();
        let mut original = original.clone();
        if original[0].get("hooks").is_some() {
            assert_eq!(handlers.as_array().unwrap().len(), 1, "{name}");
            assert_eq!(original[0]["matcher"], handlers[0]["matcher"], "{name}");
            original = original[0]["hooks"].clone();
            handlers = handlers[0]["hooks"].clone();
        }
        let [real, recorder] = handlers.as_array().unwrap().as_slice() else {
            panic!("{name}: a real handler and a recorder, saw {handlers}");
        };
        assert_eq!(json!([real]), original, "{name}");
        let mut recorder = recorder.clone();
        recorder["command"] = real["command"].clone();
        assert_eq!(&recorder, real, "{name}");
    }
    if let Some(email) = data.get_mut("user_email") {
        *email = Value::Null;
    }
    assert_eq!(json_file(&out.join("hooks.jsonl")), data);
    let names: Vec<String> =
        serde_json::from_value(json_file(&out.join("hook-env-names.jsonl"))).unwrap();
    assert!(names.contains(&"HOME".to_owned()));
    assert!(!names.contains(&text(&home)));
    let last = prepared[event].as_array().unwrap().last().unwrap()["command"]
        .as_str()
        .unwrap()
        .to_owned();
    run(&env, &repo, &["sh", "-c", &last], Some("malformed"));
    assert!(out.join("recording-error.txt").exists());
}

pub fn deferral() {
    for vendor in ["cursor", "antigravity"] {
        let work = scratch();
        check_host(vendor, &work);
        let _ = fs::remove_dir_all(work);
    }
}

fn interrupted() -> &'static Arc<AtomicBool> {
    static FLAG: std::sync::OnceLock<Arc<AtomicBool>> = std::sync::OnceLock::new();
    FLAG.get_or_init(|| {
        let flag = Arc::new(AtomicBool::new(false));
        signal_hook::flag::register(signal_hook::consts::SIGINT, flag.clone()).unwrap();
        flag
    })
}

fn input() -> Option<String> {
    let flag = interrupted();
    let stdin = rustix::stdio::stdin();
    let mut line = Vec::new();
    loop {
        if flag.load(Ordering::SeqCst) {
            return None;
        }
        if !terminal::readable(&stdin, Duration::from_millis(50)) {
            continue;
        }
        let mut byte = [0u8; 1];
        match rustix::io::read(stdin, &mut byte) {
            Ok(0) => panic!("EOF when reading a line"),
            Ok(_) if byte[0] == b'\n' => return Some(String::from_utf8(line).unwrap()),
            Ok(_) => line.push(byte[0]),
            Err(rustix::io::Errno::INTR) => {}
            Err(error) => panic!("{error}"),
        }
    }
}

fn fire(config: &Value, event: &str) {
    let entries = &config[event];
    let handlers = entries[0].get("hooks").unwrap_or(entries);
    let command = handlers.as_array().unwrap().last().unwrap()["command"]
        .as_str()
        .unwrap();
    let mut payload = json_file(Path::new(&std::env::var("AGY_FIXTURE").unwrap()));
    payload["hookEventName"] = json!(event);
    let mut child = Command::new("/bin/sh")
        .args(["-c", command])
        .stdin(Stdio::piped())
        .stdout(stand_in::output())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes())
        .unwrap();
    let status = child.wait().unwrap();
    assert!(status.success(), "{event} hook: {status}");
}

fn touch(name: &str) {
    let home = std::env::var_os("HOME").unwrap();
    fs::write(Path::new(&home).join(name), "").unwrap();
}

fn agy_session(args: &[String]) -> i32 {
    assert!(args.is_empty(), "{args:?}");
    interrupted();
    let config = json_file(Path::new(".agents/hooks.json"))["langspan-project"].clone();
    let case = std::env::var("AGY_CASE").unwrap();
    let mode_line = std::env::var("AGY_MODE_LINE").ok();
    let fires_stop = std::env::var("AGY_FIRES_STOP").unwrap() == "1";
    fire(&config, "SessionStart");
    touch("ready");
    if mode_line.as_deref() == Some("none") {
        return match input() {
            None => 17,
            Some(_) => 99,
        };
    }
    assert_eq!(input().expect("interrupted"), PROMPT);
    if case == "permission" {
        fire(&config, "PreToolUse");
    }
    touch("shown");
    assert_eq!(input().expect("interrupted"), "deny");
    if fires_stop {
        fire(&config, "PostInvocation");
        fire(&config, "Stop");
    }
    touch("idle");
    if input().is_none() {
        if fires_stop {
            fire(&config, "Stop");
        }
        return 17;
    }
    0
}

pub fn agy(args: &[String]) -> i32 {
    std::panic::catch_unwind(|| agy_session(args)).unwrap_or(1)
}

fn marker_rest(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("MARKER\t")?;
    let (stamp, rest) = rest.split_once("Z\t")?;
    (!stamp.is_empty()
        && stamp
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, 'T' | ':' | '.' | '-')))
    .then_some(rest)
}

fn capture(home: &Path, case: &str, mode_line: Option<&str>) {
    let mode = if mode_line.is_some() {
        "agy-permission-ask"
    } else {
        "agy-permission"
    };
    let fires_stop = case == "stop" || mode_line.is_some_and(|line| line != "none");
    let tools = home.join("1.5.25");
    fs::create_dir(&tools).unwrap();
    std::os::unix::fs::symlink(BINARY, tools.join("langspan")).unwrap();
    let fixture = Path::new(ROOT).join("fixtures/antigravity-1.5.14/session-start.json");
    let mut agy_env = vec![
        ("AGY_CASE", case),
        ("AGY_FIRES_STOP", if fires_stop { "1" } else { "0" }),
        ("AGY_FIXTURE", fixture.to_str().unwrap()),
    ];
    if let Some(line) = mode_line {
        agy_env.push(("AGY_MODE_LINE", line));
    }
    crate::support::write_executable(tools.join("agy"), stand_in::script("agy", &agy_env));
    let tmux = langspan::install::quote(which("tmux").to_str().unwrap());
    crate::support::write_executable(
        tools.join("tmux"),
        format!(
            r#"#!/bin/bash
if [[ $5 == attach-session ]]; then
    if [[ {mode} == agy-permission-ask && -e "$HOME/ready.seen" && ! -e "$HOME/switched" ]]; then
        touch "$HOME/switched"
        exit 0
    fi
    for state in ready shown idle; do
        [[ -e "$HOME/$state.seen" ]] && continue
        for ((i=0; i<300; i++)); do
            [[ -e "$HOME/$state" ]] && break
            /bin/sleep 0.05
        done
        [[ -e "$HOME/$state" ]] || exit 91
        touch "$HOME/$state.seen"
        if [[ $state == shown ]]; then {tmux} "${{@:1:4}}" send-keys -t cap -l deny; fi
        exit 0
    done
    exit 92
fi
if [[ $5 == send-keys && {mode} == agy-permission-ask ]]; then
    [[ -e "$HOME/switched" ]] || exit 93
    echo "${{@:8}}" >> "$HOME/keys"
fi
exec {tmux} "$@"
"#
        ),
    );
    crate::support::write_executable(
        tools.join("sleep"),
        "#!/bin/sh\nif [ \"$1\" = 10 ]; then echo grace >> \"$HOME/graces\"; else exec /bin/sleep \"$@\"; fi\n",
    );
    for tool in ["git", "uuidgen", "python3"] {
        std::os::unix::fs::symlink(which(tool), tools.join(tool)).unwrap();
    }
    let out = home.join("out");
    let (mut master, slave) = terminal::pair(0, 0);
    let mut script = Command::new("bash");
    script
        .env_clear()
        .env("HOME", home)
        .env("PATH", format!("{}:/usr/bin:/bin", tools.display()))
        .env("TERM", "xterm")
        .arg(Path::new(ROOT).join("scripts/capture-swarm-host.sh"))
        .arg(mode)
        .arg(&out)
        .current_dir(home)
        .stdin(slave.try_clone().unwrap())
        .stdout(slave.try_clone().unwrap())
        .stderr(Stdio::piped());
    let mut child = Owned::spawn(&mut script);
    drop(script);
    let mut pipe = child.child().stderr.take().unwrap();
    let errors = std::thread::spawn(move || {
        let mut errors = Vec::new();
        pipe.read_to_end(&mut errors).unwrap();
        errors
    });
    let mut replies = vec![
        ("Type YES to start", "YES"),
        ("Press Enter to open agy", ""),
    ];
    if let Some(line) = mode_line {
        replies.push(("or none if no such mode was reached.", line));
    }
    if mode_line != Some("none") {
        replies.extend([
            ("detach at idle.", ""),
            ("Type shown", "shown"),
            ("confirm the highlighted denial", ""),
            ("record idle", ""),
        ]);
    }
    replies.push(("send Ctrl-C", ""));
    for (cue, reply) in replies {
        let mut output = Vec::new();
        while !String::from_utf8_lossy(&output).contains(cue) {
            let ready = terminal::readable(&master, Duration::from_secs(25));
            assert!(
                ready && child.child().try_wait().unwrap().is_none(),
                "Missing {cue:?}: {:?}",
                String::from_utf8_lossy(&output)
            );
            output.extend(terminal::read_chunk(&mut master).unwrap_or_default());
        }
        terminal::send(&mut master, format!("{reply}\n").as_bytes());
    }
    let status = wait_for(
        "the capture script to exit",
        Duration::from_secs(30),
        || {
            child
                .child()
                .try_wait()
                .unwrap()
                .ok_or("running".to_owned())
        },
    );
    let errors = String::from_utf8_lossy(&errors.join().unwrap()).into_owned();
    drop(slave);
    assert_eq!(
        status.code(),
        Some(i32::from(mode_line == Some("none"))),
        "{errors}"
    );
    let steps = fs::read_to_string(out.join("operator-steps.txt")).unwrap();
    let mut markers: Vec<&str> = steps.lines().collect();
    assert_eq!(
        fs::read_to_string(out.join("agy-permission-exit-status.txt")).unwrap(),
        "17\n"
    );
    if let Some(line) = mode_line {
        let host = fs::read_to_string(out.join("host.txt")).unwrap();
        assert!(
            host.lines().any(|row| row == format!("mode: {mode}")),
            "{host}"
        );
        let keys = fs::read_to_string(home.join("keys")).unwrap();
        let keys: Vec<&str> = keys.lines().collect();
        if line == "none" {
            assert_eq!(keys, ["C-c"]);
            assert_eq!(
                fs::read_to_string(out.join("verdict.txt")).unwrap(),
                "no approval-required mode reached\n"
            );
            assert_eq!(
                marker_rest(markers[0]),
                Some("mode switch failed\t1"),
                "{}",
                markers[0]
            );
            return;
        }
        assert_eq!(
            keys,
            [format!("-l {PROMPT}").as_str(), "Enter", "Enter", "C-c"]
        );
        let first = markers.remove(0);
        assert_eq!(
            marker_rest(first),
            Some(format!("mode switched: {line}\t1").as_str()),
            "{first}"
        );
    }
    let before = if case == "permission" {
        "SessionStart, PreToolUse"
    } else {
        "SessionStart"
    };
    let verdict = fs::read_to_string(out.join("verdict.txt")).unwrap();
    assert_eq!(
        verdict.lines().collect::<Vec<_>>(),
        [
            format!("hooks before permission prompt: {before}"),
            format!(
                "prompt submitted to denied: {}",
                if case == "permission" {
                    "PreToolUse"
                } else {
                    "none"
                }
            ),
            format!(
                "denied to idle: {}",
                if fires_stop {
                    "PostInvocation, Stop"
                } else {
                    "none"
                }
            ),
            format!(
                "after exit requested: {}",
                if fires_stop { "Stop" } else { "none" }
            ),
            "langspan-permission-probe: absent".to_owned(),
        ]
    );
    let steps: Vec<&str> = markers
        .iter()
        .map(|m| m.split('\t').nth(2).unwrap_or_default())
        .collect();
    assert_eq!(
        steps,
        [
            "prompt submitted",
            "permission prompt shown",
            "denied",
            "idle",
            "exit requested",
            "exited"
        ]
    );
    for m in &markers {
        assert!(marker_rest(m).is_some(), "{m}");
    }
    let last = if fires_stop {
        "Stop"
    } else {
        before.rsplit(", ").next().unwrap()
    };
    assert!(
        markers[3].contains(&format!("last hook={last}")),
        "{}",
        markers[3]
    );
    assert_eq!(
        fs::read_to_string(home.join("graces"))
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        ["grace"; 3]
    );
    let screens: Vec<_> = fs::read_dir(&out)
        .unwrap()
        .filter(|entry| {
            entry
                .as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains("screen")
        })
        .collect();
    assert!(screens.is_empty(), "{screens:?}");
}

pub fn permission() {
    for case in ["permission", "silent", "stop"] {
        let home = scratch();
        capture(&home, case, None);
        let _ = fs::remove_dir_all(home);
    }
    for mode_line in ["Ask before running commands", "none"] {
        let home = scratch();
        capture(&home, "permission", Some(mode_line));
        let _ = fs::remove_dir_all(home);
    }
}
