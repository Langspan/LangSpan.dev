use super::*;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::process::{Command as Process, Stdio};
use std::time::Duration;

const BOB: &str = "00000000-0000-4000-8000-00000000000b";
const MESSAGE: &str = "refresh now returns a new token";
const MOVED: &str = "moved under your work";

fn main_changed_code_alice_edited_and_bob_wrote_to_her() -> Fixture {
    let f = Fixture::new();
    let file = "src/lib.rs";
    f.prompt();
    f.told_at("UserPromptSubmit", BOB, "work", &f.work());
    f.write(
        file,
        &LIB.replace("pub a: u32,", "pub a: u32,\n    pub b: u32,"),
    );
    f.on_main(
        &[(file, Some(&LIB.replace("pub a: u32,", "pub a: u64,")))],
        "widen field",
    );
    let sent = f.ask(
        "message",
        langspan_core::Command::SendMessage {
            workspace_id: "work".into(),
            from: Some(format!("claude-code.{BOB}")),
            to: Some(format!("claude-code.{ALICE}")),
            text: MESSAGE.into(),
            paths: Vec::new(),
            to_paths: Vec::new(),
            sender_source: None,
        },
    );
    assert!(
        !matches!(sent, langspan_core::Outcome::Error { .. }),
        "{sent:?}"
    );
    f
}

fn event(f: &Fixture, prompt: &str) -> serde_json::Value {
    json!({
        "session_id": ALICE, "transcript_path": "/dev/null", "cwd": f.work(),
        "prompt_id": prompt, "permission_mode": "default",
        "hook_event_name": "UserPromptSubmit", "prompt": "carry on",
    })
}

fn as_a_host_runs(command: &mut Process, f: &Fixture) {
    support::no_real_host(command)
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_TEST_SETTLE_MS", "0")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("HOME", &f.base)
        .current_dir(f.work());
}

fn watcher_as_0_70_0_wrote_it(f: &Fixture) -> Process {
    let mut shell = Process::new("/bin/sh");
    as_a_host_runs(&mut shell, f);
    shell.arg("-c").arg(format!(
        "'{}' hook claude-code --state-dir '{}' --mode between-steps # langspan-managed:claude-code:user:v1",
        env!("CARGO_BIN_EXE_langspan"),
        f.state_dir().display()
    ));
    shell
}

fn told_until_git_was_quick_enough(f: &Fixture, prompt: &str) -> String {
    let mut told = String::new();
    for again in 0..5 {
        let id = match again {
            0 => prompt.to_owned(),
            n => format!("{prompt}-{n}"),
        };
        let max = langspan::hook::MAX_BUDGET.as_millis().to_string();
        let mut hook = Process::new(env!("CARGO_BIN_EXE_langspan"));
        as_a_host_runs(&mut hook, f);
        hook.args(["hook", "claude-code", "--budget-ms", &max, "--state-dir"])
            .arg(f.state_dir());
        told += &HookRun::with_git_as_set(&mut hook, &event(f, &id)).told();
        if told.contains(MOVED) {
            break;
        }
    }
    told
}

#[test]
fn the_watcher_of_an_earlier_version_takes_no_news_from_the_prompt_after_it() {
    let f = main_changed_code_alice_edited_and_bob_wrote_to_her();
    let ran = support::hook_output(&mut watcher_as_0_70_0_wrote_it(&f), &event(&f, "p2"));
    let told = told_until_git_was_quick_enough(&f, "p2");
    assert!(told.contains(MESSAGE) && told.contains(MOVED), "{told}");
    assert!(ran.status.success() && ran.stdout.is_empty(), "{ran:?}");
}

#[test]
fn the_watcher_of_an_earlier_version_takes_no_news_from_the_prompt_beside_it() {
    let f = main_changed_code_alice_edited_and_bob_wrote_to_her();
    let (mut full_so_that_telling_never_ends, reader) = UnixStream::pair().unwrap();
    full_so_that_telling_never_ends
        .set_nonblocking(true)
        .unwrap();
    while full_so_that_telling_never_ends.write(&[b' '; 1024]).is_ok() {}
    full_so_that_telling_never_ends
        .set_nonblocking(false)
        .unwrap();
    let mut watcher = watcher_as_0_70_0_wrote_it(&f)
        .stdin(Stdio::piped())
        .stdout(std::os::fd::OwnedFd::from(full_so_that_telling_never_ends))
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let input = event(&f, "p2").to_string();
    let mut stdin = watcher.stdin.take().unwrap();
    stdin.write_all(input.as_bytes()).unwrap();
    drop(stdin);
    let locks = f.state_dir().join("message-output");
    let delivers = || {
        let files = fs::read_dir(&locks).into_iter().flatten().flatten();
        let mut files = files.filter_map(|entry| fs::File::open(entry.path()).ok());
        files.any(|file| matches!(file.try_lock(), Err(fs::TryLockError::WouldBlock)))
    };
    support::wait_until(
        "the watcher to end or to tell",
        Duration::from_secs(30),
        || watcher.try_wait().unwrap().is_some() || delivers(),
    );
    let told = told_until_git_was_quick_enough(&f, "p2");
    drop(reader);
    watcher.wait().unwrap();
    assert!(told.contains(MESSAGE) && told.contains(MOVED), "{told}");
}
