//! `langspan hook`: the driver each host's hook runs, one event per process.

use crate::checks::landing::consent::hand_in;
use crate::cli::flags::{ParsedOptions, number, parse_options, state_dir, without_unknown};
use crate::cli::options::switch;
use crate::cli::setup::start_for_a_hook;
use crate::hook::{antigravity, claude_code, codex};
use crate::install::Vendor;
use std::{path::PathBuf, process::ExitCode};

const GROK_RUNNER_INJECTED_HOOK_EVENT_ENV: &str = "GROK_HOOK_EVENT";

/// Entries that an earlier version left, in one project or as 0.70.0's background watcher, do
/// nothing: the person's own hooks run beside them and would lose their news to a second run.
const OF_AN_EARLIER_VERSION: [&str; 2] = ["--workspace", "--mode"];

pub(crate) fn hook(input: Vec<String>) -> ExitCode {
    let host = input.get(1).and_then(|name| Vendor::from_name(name));
    // Antigravity documents a JSON answer for every event, and 1.5.14 reads
    // `{}` on `PreToolUse` as a refusal, so it gets its event's fallback:
    // the explicit allow there, else `{}`.
    let fallback: Option<&'static str> = match host {
        Some(Vendor::Antigravity) => Some(antigravity::fallback(
            input
                .windows(2)
                .find(|pair| pair[0] == "--event")
                .map(|pair| pair[1].as_str()),
        )),
        _ => None,
    };
    if let Some(fallback) = fallback {
        let default = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            use std::io::Write;
            let mut stdout = std::io::stdout().lock();
            let _ = stdout
                .write_all(fallback.as_bytes())
                .and_then(|()| stdout.flush());
            default(info);
        }));
    }
    let of_an_earlier_version =
        (input.iter()).any(|word| OF_AN_EARLIER_VERSION.contains(&word.as_str()));
    let result = (|| -> Result<u8, crate::Error> {
        let ParsedOptions {
            args, mut options, ..
        } = parse_options(without_unknown(input))?;
        let vendor = match args.as_slice() {
            [hook, name] if hook == "hook" => Vendor::from_name(name),
            _ => None,
        }
        .ok_or(
            "usage: langspan hook claude-code|codex|antigravity [--event NAME] [--caller grok]",
        )?;
        let native_grok = match options.remove("--caller").as_deref() {
            None => false,
            Some("grok") if vendor == Vendor::ClaudeCode => true,
            Some(_) => return Err("--caller takes grok on a claude-code hook".into()),
        };
        let of_grok = vendor == Vendor::ClaudeCode
            && !native_grok
            && std::env::var_os(GROK_RUNNER_INJECTED_HOOK_EVENT_ENV)
                .is_some_and(|event| !event.is_empty());
        if of_an_earlier_version || of_grok {
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(1500);
            let _ = crate::hook::read_stdin_until(deadline);
            print!("{}", fallback.unwrap_or_default());
            return Ok(0);
        }
        let event = match (vendor.names_event(), options.remove("--event")) {
            (true, Some(event)) if vendor.hook_events().contains(&event.as_str()) => Some(event),
            (true, Some(event)) => {
                return Err(format!(
                    "--event {event:?} is not an event LangSpan handles for {}",
                    vendor.name()
                )
                .into());
            }
            (true, None) => {
                return Err(format!("{} hooks need --event NAME", vendor.name()).into());
            }
            (false, Some(_)) => {
                return Err(format!("--event is not used for {}", vendor.name()).into());
            }
            (false, None) => None,
        };
        let mut config = crate::hook::Config {
            native_grok,
            ttl_ms: number(&mut options, "--ttl-ms", 30_000)?,
            budget: std::time::Duration::from_millis(number(&mut options, "--budget-ms", 1500)?),
            share_prompt: switch(&mut options, "--prompt-summary")?,
            ..crate::hook::Config::new(state_dir(&mut options)?, vendor)
        };
        let deadline = hook_deadline(&mut config)?;
        let input = crate::hook::read_stdin_until(deadline);
        start_for_a_hook();
        if let Ok(bytes) = &input {
            capture(bytes, &args[1]);
        }
        let reply = match &input {
            Ok(bytes) => match vendor {
                Vendor::Codex => told_to_hand_in(
                    codex::run_until(bytes.as_slice(), &config, deadline),
                    bytes,
                    &config,
                    deadline,
                ),
                Vendor::Antigravity => antigravity::run_until(
                    bytes.as_slice(),
                    &config,
                    event.as_deref().unwrap_or_default(),
                    deadline,
                ),
                Vendor::ClaudeCode => claude_code::run_until(bytes.as_slice(), &config, deadline),
            },
            Err(error) => crate::hook::Reply {
                stdout: fallback.unwrap_or_default().into(),
                ..crate::hook::Reply::none(
                    if error.kind() == std::io::ErrorKind::TimedOut {
                        "timeout"
                    } else {
                        "unknown"
                    },
                    error.to_string(),
                )
            },
        };
        Ok(write_reply(reply, &input, &config, deadline))
    })();
    match result {
        Ok(code) => ExitCode::from(code),
        // Exit 1 is a non-blocking error for Claude Code.
        Err(error) => {
            if let Some(fallback) = fallback {
                print!("{fallback}");
            }
            crate::cli::program::log_line(
                &serde_json::json!({"level":"error","event":"langspan_hook","coverage":"unknown","message":error.to_string()}),
            );
            ExitCode::FAILURE
        }
    }
}

fn told_to_hand_in(
    mut reply: crate::hook::Reply,
    event: &[u8],
    config: &crate::hook::Config,
    deadline: std::time::Instant,
) -> crate::hook::Reply {
    #[derive(serde::Deserialize)]
    struct Start {
        hook_event_name: String,
        cwd: PathBuf,
    }
    let Some(Start { cwd, .. }) = serde_json::from_slice(event)
        .ok()
        .filter(|start: &Start| start.hook_event_name == "SessionStart")
    else {
        return reply;
    };
    let (found, answer) = std::sync::mpsc::channel();
    let state_dir = config.state_dir.clone();
    std::thread::spawn(move || found.send(hand_in(&state_dir, &cwd)));
    let left = deadline.saturating_duration_since(std::time::Instant::now());
    let Ok(Some(what_follows)) = answer.recv_timeout(left) else {
        return reply;
    };
    let said = format!(
        "LangSpan: hand in each finished piece yourself: make one commit of it, then run `langspan land HEAD`, in exactly these words. {what_follows} If the answer names another commit than yours, name yours instead of HEAD."
    );
    let earlier = crate::hosts::port::context(&reply);
    let context = earlier.map_or_else(|| said.clone(), |earlier| format!("{earlier}\n\n{said}"));
    reply.stdout = crate::hook::Reply::told("SessionStart", &context);
    reply
}

fn write_reply(
    reply: crate::hook::Reply,
    event: &std::io::Result<Vec<u8>>,
    config: &crate::hook::Config,
    deadline: std::time::Instant,
) -> u8 {
    let reply = crate::hook::unknown_tool::told(reply, event, config);
    if let Err(error) = write_output(reply.stdout.as_bytes()) {
        crate::cli::program::log_line(
            &serde_json::json!({"level":"error","event":"langspan_hook","coverage":"output_failed","detail":format!("could not write the complete hook reply: {error}")}),
        );
        return 1;
    }
    for note in reply.unfinished {
        let _ = note.set_len(0);
    }
    for (command, _lock) in reply.message_output {
        let langspan_core::Command::ConfirmMessageOutput {
            session_id,
            brief_id,
            message_ids,
            inflight_keys,
        } = &command
        else {
            continue;
        };
        let mut ids = vec![session_id.as_str(), brief_id.as_str()];
        ids.extend(message_ids.iter().map(String::as_str));
        let prefix = if inflight_keys.is_empty() {
            "confirm-message-output"
        } else {
            ids.push("");
            ids.extend(inflight_keys.iter().map(String::as_str));
            "confirm-brief-output"
        };
        let request =
            crate::protocol::Request::new(crate::hook::wire_id(prefix, &ids), command.clone());
        match crate::ipc::client::call_until(&config.state_dir, &request, deadline) {
            Ok(answer)
                if matches!(
                    answer.outcome,
                    langspan_core::Outcome::MessageOutputConfirmed { .. }
                ) => {}
            _ => crate::cli::program::log_line(
                &serde_json::json!({"level":"warn","event":"message_output_unconfirmed","brief_id":brief_id}),
            ),
        }
    }
    log_reply(&mut std::io::stderr().lock(), reply.coverage, &reply.detail);
    0
}

fn log_reply(out: &mut impl std::io::Write, coverage: &str, detail: &str) {
    let _ = crate::text::write_log_line(
        out,
        &serde_json::json!({"level":"info","event":"langspan_hook","coverage":coverage,"detail":detail}),
    );
}

/// Stdout treats an invalid descriptor as a successful write. A hook that
/// counts a reply as delivered needs the operating system's write result.
fn write_output(bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let stdout = std::io::stdout();
    if bytes.is_empty() {
        return Ok(());
    }
    let output = std::os::fd::AsFd::as_fd(&stdout).try_clone_to_owned()?;
    std::fs::File::from(output).write_all(bytes)
}

/// Opt-in, for capturing what a real host sends so it can become a
/// fixture. Off unless `LANGSPAN_CAPTURE_DIR` names an existing directory;
/// a failure to write is ignored and never changes the hook's answer.
fn capture(bytes: &[u8], event: &str) {
    use std::io::Write;
    let Some(dir) = std::env::var_os("LANGSPAN_CAPTURE_DIR").map(PathBuf::from) else {
        return;
    };
    if dir.is_dir() {
        let name = format!(
            "{event}-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let _ = options
            .open(dir.join(name))
            .and_then(|mut file| file.write_all(bytes));
    }
}

fn hook_deadline(config: &mut crate::hook::Config) -> Result<std::time::Instant, crate::Error> {
    hook_deadline_with(config, effective_budget)
}

fn hook_deadline_with(
    config: &mut crate::hook::Config,
    adjust: impl FnOnce(std::time::Duration) -> std::time::Duration,
) -> Result<std::time::Instant, crate::Error> {
    if !(1..=60_000).contains(&config.ttl_ms)
        || !(1..=crate::hook::MAX_BUDGET.as_millis()).contains(&config.budget.as_millis())
    {
        return Err("hook limits: --ttl-ms 1..60000 and --budget-ms 1..4000".into());
    }
    config.budget = adjust(config.budget);
    Ok(std::time::Instant::now() + config.budget)
}

#[cfg(debug_assertions)]
fn effective_budget_from(
    budget: std::time::Duration,
    override_ms: Option<&str>,
) -> std::time::Duration {
    override_ms
        .and_then(|text| text.trim().parse::<u64>().ok())
        .filter(|ms| (1..=30_000).contains(ms))
        .map_or(budget, |ms| {
            budget.max(std::time::Duration::from_millis(ms * 2 + 2_000))
        })
}

#[cfg(debug_assertions)]
fn hook_budget_from(budget: std::time::Duration, override_ms: Option<&str>) -> std::time::Duration {
    override_ms
        .and_then(|text| text.trim().parse::<u64>().ok())
        .filter(|ms| (1..=30_000).contains(ms))
        .map_or(budget, |ms| {
            budget.max(std::time::Duration::from_millis(ms))
        })
}

#[cfg(debug_assertions)]
fn effective_budget(budget: std::time::Duration) -> std::time::Duration {
    effective_budget_from(
        budget,
        std::env::var("LANGSPAN_TEST_CONFLICT_WAIT_MS")
            .ok()
            .as_deref(),
    )
    .max(hook_budget_from(
        budget,
        std::env::var("LANGSPAN_TEST_HOOK_BUDGET_MS")
            .ok()
            .as_deref(),
    ))
}

#[cfg(not(debug_assertions))]
fn effective_budget(budget: std::time::Duration) -> std::time::Duration {
    budget
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[derive(Default)]
    struct WriteRecorder(Vec<Vec<u8>>);

    impl std::io::Write for WriteRecorder {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.push(buf.to_vec());
            Ok(buf.len())
        }

        fn write_all(&mut self, buf: &[u8]) -> std::io::Result<()> {
            self.0.push(buf.to_vec());
            Ok(())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_hook_record_reaches_stderr_in_one_write() {
        let mut out = WriteRecorder::default();
        let detail =
            "admitted src/a.rs for this session; a peer is editing src/b.rs nearby. ".repeat(3);
        log_reply(&mut out, "admitted", &detail);
        assert_eq!(out.0.len(), 1, "one record took {} writes", out.0.len());
        assert!(out.0[0].ends_with(b"\n"));
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&out.0[0]).unwrap(),
            serde_json::json!({"level":"info","event":"langspan_hook","coverage":"admitted","detail":detail})
        );
    }

    fn test_config(budget_ms: u64) -> crate::hook::Config {
        crate::hook::Config {
            budget: Duration::from_millis(budget_ms),
            ..crate::hook::Config::new(PathBuf::new(), Vendor::ClaudeCode)
        }
    }

    #[test]
    fn effective_budget_keeps_the_production_budget_and_bounds_the_debug_override() {
        assert_eq!(crate::hook::MAX_BUDGET, Duration::from_secs(4));
        let default = Duration::from_millis(1_500);
        let max = Duration::from_secs(4);
        #[cfg(debug_assertions)]
        {
            assert_eq!(effective_budget_from(default, None), default);
            assert_eq!(effective_budget_from(max, None), max);
            assert_eq!(effective_budget_from(default, Some("")), default);
            assert_eq!(effective_budget_from(default, Some("0")), default);
            assert_eq!(effective_budget_from(default, Some("30001")), default);
            assert_eq!(effective_budget_from(default, Some("abc")), default);
            assert_eq!(
                effective_budget_from(default, Some("1")),
                Duration::from_millis(2_002)
            );
            assert_eq!(effective_budget_from(max, Some("1")), max);
            assert_eq!(
                effective_budget_from(default, Some("20000")),
                Duration::from_secs(42)
            );
            assert_eq!(
                effective_budget_from(max, Some("20000")),
                Duration::from_secs(42)
            );
            assert_eq!(
                effective_budget_from(max, Some("30000")),
                Duration::from_secs(62)
            );
            if std::env::var_os("LANGSPAN_TEST_CONFLICT_WAIT_MS").is_none()
                && std::env::var_os("LANGSPAN_TEST_HOOK_BUDGET_MS").is_none()
            {
                assert_eq!(effective_budget(default), default);
            }
        }
        #[cfg(not(debug_assertions))]
        {
            assert_eq!(effective_budget(default), default);
            assert_eq!(effective_budget(max), max);
        }
    }

    #[test]
    fn hook_budget_keeps_the_production_budget_and_bounds_the_debug_override() {
        assert_eq!(crate::hook::MAX_BUDGET, Duration::from_secs(4));
        let default = Duration::from_millis(1_500);
        let max = Duration::from_secs(4);
        #[cfg(debug_assertions)]
        {
            assert_eq!(hook_budget_from(default, None), default);
            assert_eq!(hook_budget_from(max, None), max);
            for invalid in ["", "0", "30001", "abc", "-1"] {
                assert_eq!(hook_budget_from(default, Some(invalid)), default);
            }
            assert_eq!(hook_budget_from(default, Some("1")), default);
            assert_eq!(
                hook_budget_from(default, Some("1501")),
                Duration::from_millis(1_501)
            );
            assert_eq!(hook_budget_from(max, Some("1")), max);
            assert_eq!(
                hook_budget_from(default, Some("20000")),
                Duration::from_secs(20)
            );
            assert_eq!(
                hook_budget_from(max, Some("30000")),
                Duration::from_secs(30)
            );
            let mut over = test_config(4_001);
            let err =
                hook_deadline_with(&mut over, |budget| hook_budget_from(budget, Some("20000")))
                    .unwrap_err()
                    .to_string();
            assert!(err.contains("--budget-ms 1..4000"), "{err}");

            let mut at_max = test_config(4_000);
            assert!(
                hook_deadline_with(&mut at_max, |budget| {
                    hook_budget_from(budget, Some("20000"))
                })
                .is_ok()
            );
            assert_eq!(at_max.budget, Duration::from_secs(20));
        }
        #[cfg(not(debug_assertions))]
        {
            assert_eq!(effective_budget(default), default);
            assert_eq!(effective_budget(max), max);
        }
    }

    #[test]
    fn hook_rejects_budget_above_max_budget_regardless_of_override() {
        assert_eq!(
            hook(vec![
                "hook".into(),
                "claude-code".into(),
                "--budget-ms".into(),
                "4001".into(),
            ]),
            ExitCode::FAILURE
        );
        let mut over = test_config(4_001);
        let err = hook_deadline(&mut over).unwrap_err().to_string();
        assert!(err.contains("--budget-ms 1..4000"), "{err}");
        #[cfg(debug_assertions)]
        {
            let mut over_with_override = test_config(4_001);
            let err = hook_deadline_with(&mut over_with_override, |budget| {
                effective_budget_from(budget, Some("20000"))
            })
            .unwrap_err()
            .to_string();
            assert!(err.contains("--budget-ms 1..4000"), "{err}");

            let mut at_max = test_config(4_000);
            assert!(
                hook_deadline_with(&mut at_max, |budget| {
                    effective_budget_from(budget, Some("20000"))
                })
                .is_ok()
            );
            assert_eq!(at_max.budget, Duration::from_secs(42));
        }
    }
}
