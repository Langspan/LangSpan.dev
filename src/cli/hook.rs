//! `langspan hook`: the driver each host's hook runs, one event per process.

use crate::flags::{ParsedOptions, number, parse_options, state_dir};
use langspan::cli::options::{no_unused_options, outline_reads, presence, switch, usage};
use langspan::cli::setup::start_coordinator;
use langspan::hook::{antigravity, claude_code, codex, cursor, gemini_removed, hermes};
use langspan::install::Vendor;
use std::{path::PathBuf, process::ExitCode};

pub(crate) fn hook(input: Vec<String>) -> ExitCode {
    // An earlier release's Gemini CLI hook: allowed, nothing coordinated or
    // recorded, whatever its options say (issue #246).
    let host = input.get(1).and_then(|name| Vendor::from_name(name));
    if host.is_some_and(Vendor::removed) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(1500);
        let event = langspan::hook::read_stdin_until(deadline).unwrap_or_default();
        let root = input
            .windows(2)
            .find(|pair| pair[0] == "--root")
            .map(|pair| pair[1].as_str());
        print!("{}", gemini_removed::ANSWER);
        if let Some(notice) = gemini_removed::notice_for(&event, root) {
            eprintln!("{notice}");
        }
        return ExitCode::SUCCESS;
    }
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
    // The between-step watcher runs in the background, where exit 2 wakes
    // the model: it exits 2 only to tell a notice, and 0 for every failure,
    // its options' included (issue #288).
    let background_watcher = host == Some(Vendor::ClaudeCode)
        && input
            .windows(2)
            .any(|pair| pair[0] == "--mode" && pair[1] == langspan::hook::between_steps::MODE);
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
    let result = (|| -> Result<u8, langspan::Error> {
        let ParsedOptions {
            args, mut options, ..
        } = parse_options(input)?;
        let vendor = match args.as_slice() {
            [hook, name] if hook == "hook" => Vendor::from_name(name),
            _ => None,
        }
        .ok_or(
            "usage: langspan hook claude-code|codex|cursor|antigravity|hermes [--event NAME] [--workspace ID --root DIR]",
        )?;
        // Only a host whose events do not name themselves takes `--event`,
        // and it must be one the install registers.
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
        // Without a workspace and root, the hook is the user-level form and
        // takes both from each event's working directory.
        let (workspace_id, root, user_level) =
            match (options.remove("--workspace"), options.remove("--root")) {
                (Some(workspace), Some(root)) => (workspace, root.into(), false),
                (None, None) => (String::new(), PathBuf::new(), true),
                _ => {
                    return Err(
                        "--workspace and --root go together; omit both for the user-level form"
                            .into(),
                    );
                }
            };
        let presence = presence(&mut options)?;
        // The between-step watcher (issue #214): Claude Code only.
        let watcher = match options.remove("--mode") {
            None => false,
            Some(mode)
                if mode == langspan::hook::between_steps::MODE && vendor == Vendor::ClaudeCode =>
            {
                true
            }
            Some(mode) => {
                return Err(format!(
                    "--mode {mode:?} is not a hook mode for {}; only claude-code takes --mode {}",
                    vendor.name(),
                    langspan::hook::between_steps::MODE
                )
                .into());
            }
        };
        let mut config = langspan::hook::Config {
            state_dir: state_dir(&mut options)?,
            workspace_id,
            root,
            vendor,
            user_level,
            ttl_ms: number(&mut options, "--ttl-ms", 30_000)?,
            budget: std::time::Duration::from_millis(number(&mut options, "--budget-ms", 1500)?),
            share_prompt: switch(&mut options, "--prompt-summary")?,
            code_briefing: switch(&mut options, "--code-briefing")?,
            presence: presence.shown,
            presence_window_ms: presence.window_ms(),
            outline_reads: outline_reads(&mut options)?,
            usage: usage(&mut options)?,
        };
        no_unused_options(&options)?;
        let deadline = hook_deadline(&mut config)?;
        let input = langspan::hook::read_stdin_until(deadline);
        // A watcher starts no coordinator and writes nothing to stdout. On
        // exit 2 its stderr is the notice Claude Code shows the model, so
        // the log line is written only when it does not wake the session.
        if watcher {
            let watched = match &input {
                // A panic is a bug, but must not become the host's error.
                Ok(bytes) => std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    langspan::hook::between_steps::watch(bytes, &config)
                }))
                .unwrap_or_else(|_| langspan::hook::between_steps::Watched {
                    exit: 0,
                    stderr: String::new(),
                    detail: "the watcher stopped on an internal error (a panic); report it".into(),
                }),
                Err(error) => langspan::hook::between_steps::Watched {
                    exit: 0,
                    stderr: String::new(),
                    detail: error.to_string(),
                },
            };
            if watched.exit == langspan::hook::between_steps::WAKE {
                eprint!("{}", watched.stderr);
                return Ok(langspan::hook::between_steps::WAKE);
            }
            eprintln!(
                "{}",
                serde_json::json!({"level":"info","event":"langspan_between_steps","detail":watched.detail})
            );
            return Ok(0);
        }
        // At most half of what is left, so the event itself keeps the rest.
        let now = std::time::Instant::now();
        start_coordinator(
            &config.state_dir,
            now + deadline.saturating_duration_since(now) / 2,
        );
        if let Ok(bytes) = &input {
            capture(bytes, &args[1]);
        }
        let reply = match input {
            Ok(bytes) => match vendor {
                Vendor::Codex => codex::run_until(bytes.as_slice(), &config, deadline),
                Vendor::Cursor => cursor::run_until(bytes.as_slice(), &config, deadline),
                // Answered before any of this, above.
                Vendor::Gemini => langspan::hook::Reply {
                    stdout: gemini_removed::ANSWER.into(),
                    ..langspan::hook::Reply::none("unsupported", "Gemini CLI support was removed")
                },
                Vendor::Antigravity => antigravity::run_until(
                    bytes.as_slice(),
                    &config,
                    event.as_deref().unwrap_or_default(),
                    deadline,
                ),
                Vendor::ClaudeCode => claude_code::run_until(bytes.as_slice(), &config, deadline),
                Vendor::Hermes => hermes::run_until(bytes.as_slice(), &config, deadline),
            },
            Err(error) => langspan::hook::Reply {
                stdout: fallback.unwrap_or_default().into(),
                ..langspan::hook::Reply::none(
                    if error.kind() == std::io::ErrorKind::TimedOut {
                        "timeout"
                    } else {
                        "unknown"
                    },
                    error.to_string(),
                )
            },
        };
        Ok(write_reply(reply, &config.state_dir, deadline))
    })();
    match result {
        Ok(code) => ExitCode::from(code),
        // Exit 1 is a non-blocking error for Claude Code. Only the background
        // between-step watcher exits 2, to wake the model (above).
        Err(error) if background_watcher => {
            eprintln!(
                "{}",
                serde_json::json!({"level":"error","event":"langspan_between_steps","detail":error.to_string()})
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            if let Some(fallback) = fallback {
                print!("{fallback}");
            }
            eprintln!(
                "{}",
                serde_json::json!({"level":"error","event":"langspan_hook","coverage":"unknown","message":error.to_string()})
            );
            ExitCode::FAILURE
        }
    }
}

fn write_reply(
    reply: langspan::hook::Reply,
    state_dir: &std::path::Path,
    deadline: std::time::Instant,
) -> u8 {
    if let Err(error) = write_output(reply.stdout.as_bytes()) {
        eprintln!(
            "{}",
            serde_json::json!({"level":"error","event":"langspan_hook","coverage":"output_failed","detail":format!("could not write the complete hook reply: {error}")})
        );
        return 1;
    }
    for (command, lock) in reply.message_output {
        if let langspan_core::Command::ObserveSessionWaiting { session_id, .. } = &command {
            drop(lock);
            let id = crate::check::unique("waiting", &[session_id]);
            let request = langspan::protocol::Request::new(id, command);
            let _ = langspan::ipc::client::call_until(state_dir, &request, deadline);
            continue;
        }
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
        let request = langspan::protocol::Request::new(
            langspan::hook::wire_id(prefix, &ids),
            command.clone(),
        );
        match langspan::ipc::client::call_until(state_dir, &request, deadline) {
            Ok(answer)
                if matches!(
                    answer.outcome,
                    langspan_core::Outcome::MessageOutputConfirmed { .. }
                ) => {}
            _ => eprintln!(
                "{}",
                serde_json::json!({"level":"warn","event":"message_output_unconfirmed","brief_id":brief_id})
            ),
        }
    }
    eprintln!(
        "{}",
        serde_json::json!({"level":"info","event":"langspan_hook","coverage":reply.coverage,"detail":reply.detail})
    );
    0
}

/// Stdout treats an invalid descriptor as a successful write. A hook that
/// counts a reply as delivered needs the operating system's write result.
fn write_output(bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let stdout = std::io::stdout();
    if bytes.is_empty() {
        return Ok(());
    }
    #[cfg(unix)]
    let output = std::os::fd::AsFd::as_fd(&stdout).try_clone_to_owned()?;
    #[cfg(windows)]
    let output = std::os::windows::io::AsHandle::as_handle(&stdout).try_clone_to_owned()?;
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
        // On Windows the file takes the ACL of the directory the user named.
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let _ = options
            .open(dir.join(name))
            .and_then(|mut file| file.write_all(bytes));
    }
}

fn hook_deadline(
    config: &mut langspan::hook::Config,
) -> Result<std::time::Instant, langspan::Error> {
    hook_deadline_with(config, effective_budget)
}

fn hook_deadline_with(
    config: &mut langspan::hook::Config,
    adjust: impl FnOnce(std::time::Duration) -> std::time::Duration,
) -> Result<std::time::Instant, langspan::Error> {
    if !(1..=60_000).contains(&config.ttl_ms)
        || !(1..=langspan::hook::MAX_BUDGET.as_millis()).contains(&config.budget.as_millis())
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

    fn test_config(budget_ms: u64) -> langspan::hook::Config {
        langspan::hook::Config {
            state_dir: PathBuf::new(),
            workspace_id: String::new(),
            root: PathBuf::new(),
            vendor: Vendor::ClaudeCode,
            user_level: true,
            ttl_ms: 30_000,
            budget: Duration::from_millis(budget_ms),
            share_prompt: false,
            code_briefing: false,
            presence: false,
            presence_window_ms: 0,
            outline_reads: false,
            usage: false,
        }
    }

    #[test]
    fn effective_budget_keeps_the_production_budget_and_bounds_the_debug_override() {
        assert_eq!(langspan::hook::MAX_BUDGET, Duration::from_secs(4));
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
        assert_eq!(langspan::hook::MAX_BUDGET, Duration::from_secs(4));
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
