//! The commands answered on this machine without a daemon request:
//! `commit --mine`, `status --mine`, `adopt`, `statusline`, `count`,
//! `events verify`, `replay`, `conformance`, `notify` and `demo`.

use crate::check::unique;
use crate::flags::number;
use langspan::cli::options::no_unused_options;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub(crate) fn root_dir(options: &mut BTreeMap<String, String>) -> Result<PathBuf, langspan::Error> {
    match options.remove("--root") {
        Some(root) => Ok(PathBuf::from(root)),
        None => Ok(std::env::current_dir()?),
    }
}

pub(crate) fn resolve_session(
    state_dir: &Path,
    root: &Path,
    session: Option<String>,
) -> Result<String, langspan::Error> {
    match session {
        Some(session) => Ok(session),
        None => langspan::ownership::commit::running_session(state_dir, root),
    }
}

fn print_output<T: serde::Serialize>(
    value: &T,
    json: bool,
    text: impl FnOnce(&T) -> String,
) -> Result<(), langspan::Error> {
    if json {
        println!("{}", serde_json::to_string(value)?);
    } else {
        println!("{}", text(value));
    }
    Ok(())
}

/// `commit --shared PATH...`: commit the named files whole, other sessions'
/// lines in them included and credited, once the declared gate passes on
/// exactly the commit.
fn commit_shared(
    state_dir: &Path,
    paths: &[&str],
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    let paths: Vec<String> = paths.iter().map(|path| (*path).to_owned()).collect();
    let message = options.remove("--message").ok_or(
        "a commit message is required: use -m MESSAGE or --message MESSAGE for each paragraph",
    )?;
    let root = root_dir(options)?;
    let session = options.remove("--session");
    let wait = match options.remove("--wait-s") {
        Some(seconds) => seconds
            .parse::<u64>()
            .ok()
            .filter(|seconds| *seconds <= 3600)
            .ok_or("--wait-s takes whole seconds, at most 3600")?,
        None => 0,
    };
    no_unused_options(options)?;
    let sender_source = if session.is_some() {
        "given"
    } else {
        "shell_hook"
    };
    let session = resolve_session(state_dir, &root, session)?;
    let mut gate = |[checkout, workspace, base, commit, tree]: [&str; 5]| {
        use langspan::checks::landing::commit_gate::{self, Verdict};
        use langspan::ownership::commit_shared::GateRun;
        Ok(
            match commit_gate::run(
                state_dir,
                Path::new(checkout),
                workspace,
                (base, commit, tree),
            )? {
                Verdict::NotDeclared => GateRun::NotDeclared,
                Verdict::Passed(log) => GateRun::Passed(log),
                Verdict::Failed(log) => GateRun::Failed(log),
                Verdict::Unfinished(log) => GateRun::Unfinished(log),
            },
        )
    };
    let report = langspan::ownership::commit_shared::commit_shared(
        state_dir,
        &root,
        (&session, sender_source),
        (&message, &paths),
        Duration::from_secs(wait),
        &mut gate,
    )?;
    if json {
        println!("{}", serde_json::to_value(&report)?);
    } else {
        println!("{}", report.text());
    }
    Ok(report.exit_code())
}

/// `commit --mine [PATH...]`: commit only this session's own changes (ADR
/// 0026), or only those of the named files (issue #685).
fn commit_mine(
    state_dir: &Path,
    paths: &[&str],
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    if options.remove("--shared").is_some() {
        return commit_shared(state_dir, paths, options, json);
    }
    if options.remove("--mine").is_none() {
        return Err(
            "`commit` needs --mine or --shared: langspan commit --shared -m MESSAGE [--wait-s SECONDS] PATH... | langspan commit --mine -m MESSAGE [-m MESSAGE]... [--adopt SESSION] [--same-task] [--handoff SESSION [--report PATH]] [--session ID] [--root DIR] [PATH...]\nRepeat -m or --message for each paragraph."
                .into(),
        );
    }
    let paths: Vec<String> = paths.iter().map(|path| (*path).to_owned()).collect();
    let message = options.remove("--message").ok_or(
        "a commit message is required: use -m MESSAGE or --message MESSAGE for each paragraph",
    )?;
    let root = root_dir(options)?;
    let session = options.remove("--session");
    let adopt = options.remove("--adopt");
    let same_task = options.remove("--same-task").is_some();
    let handoff = options.remove("--handoff");
    let report_path = options.remove("--report");
    if report_path.is_some() && handoff.is_none() {
        return Err("--report goes with --handoff SESSION".into());
    }
    no_unused_options(options)?;
    let sender_source = if session.is_some() {
        "given"
    } else {
        "shell_hook"
    };
    let session = resolve_session(state_dir, &root, session)?;
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut adopted = Vec::new();
    if let Some(from) = &adopt {
        let request_id = unique("adopt", &[&session, from]);
        adopted.push(langspan::ownership::adopt::adopt(
            state_dir,
            &request_id,
            &session,
            from,
            deadline,
        )?);
    }
    if same_task {
        adopted.extend(langspan::ownership::adopt::adopt_same_task(
            state_dir, &root, &session, deadline,
        )?);
    }
    let report = langspan::ownership::commit::commit_mine(
        state_dir,
        &root,
        (&session, sender_source),
        &message,
        &paths,
    )?;
    let handed = handoff.map(|to| {
        langspan::ownership::commit::hand_off(
            state_dir,
            &root,
            &report,
            (sender_source, &to),
            report_path.as_deref(),
            Instant::now() + Duration::from_secs(30),
        )
        .unwrap_or_else(|error| format!("Could not hand off to {to}: {error}"))
    });
    if json {
        let mut value = serde_json::to_value(&report)?;
        if let Some(map) = value.as_object_mut() {
            if !adopted.is_empty() {
                map.insert("adopted".into(), serde_json::to_value(&adopted)?);
            }
            if let Some(handed) = &handed {
                map.insert("handoff".into(), handed.clone().into());
            }
        }
        println!("{value}");
    } else {
        for adoption in &adopted {
            println!("{}", adoption.text());
        }
        println!("{}", report.text());
        if let Some(handed) = &handed {
            println!("{handed}");
        }
    }
    Ok(report.exit_code())
}

/// `commit --mine` and `git-hook`: the commands about commits in a shared checkout.
pub(crate) fn git(
    state_dir: &Path,
    words: &[&str],
    apply: bool,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    match words {
        ["commit", paths @ ..] => commit_mine(state_dir, paths, options, json),
        _ => git_hook(state_dir, words, apply, options, json),
    }
}

/// `git-hook install|remove [pre-commit|pre-push] [--apply]` and `git-hook run`:
/// the Git hooks that hold a commit made outside an agent shell once (roadmap
/// B8) and judge an agent's push (ADR 0007).
fn git_hook(
    state_dir: &Path,
    words: &[&str],
    apply: bool,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    use langspan::ownership::commit::git_hook as hook;
    let root = root_dir(options)?;
    no_unused_options(options)?;
    let (action, name) = match words {
        ["git-hook", action] => (*action, "pre-commit"),
        ["git-hook", action, name @ ("pre-commit" | "pre-push"), ..] => (*action, *name),
        _ => ("", ""),
    };
    let binary = langspan::install::installed_executable(&std::env::current_exe()?)?;
    let absolute = std::path::absolute(state_dir)?;
    let configured = || name == "pre-push" && hook::runs_configured_hooks();
    let unchanged = "the pre-push hook in your Git settings is already as asked";
    let (change, installed) = match (action, words.get(3..).unwrap_or_default()) {
        ("install", []) if configured() => {
            let program = Some((binary.as_path(), absolute.as_path()));
            let change = hook::configure_push_hook(None, program, apply)?;
            (change.ok_or(unchanged)?, true)
        }
        ("remove", []) if configured() => {
            let change = hook::configure_push_hook(None, None, apply)?;
            (change.ok_or(unchanged)?, false)
        }
        ("install", []) => (hook::install(&root, name, &binary, &absolute, apply)?, true),
        ("remove", []) => (hook::remove(&root, name, apply)?, false),
        ("run", []) if name == "pre-commit" => {
            return Ok(match hook::pre_commit(state_dir, &root) {
                hook::Verdict::Pass(note) => {
                    if let Some(note) = note {
                        eprintln!("{note}");
                    }
                    0
                }
                hook::Verdict::Hold(message) => {
                    eprintln!("{message}");
                    hook::HOLD_EXIT
                }
            });
        }
        ("run", [remote, url]) if name == "pre-push" => {
            let refs = std::io::read_to_string(std::io::stdin())?;
            let refused = langspan::hook::pre_push(&absolute, &root, remote, url, &refs);
            return Ok(match refused {
                Some(reason) => {
                    eprintln!("{reason}");
                    hook::HOLD_EXIT
                }
                None => 0,
            });
        }
        _ => {
            return Err(
                "usage: langspan git-hook install|remove [pre-commit|pre-push] [--root DIR] [--apply], or git-hook run pre-commit|pre-push"
                    .into(),
            );
        }
    };
    if json {
        println!(
            "{}",
            serde_json::json!({
                "path": change.path,
                "applied": change.applied,
                "content": change.content,
            })
        );
    } else {
        println!("{}", change.text(installed));
    }
    Ok(0)
}

/// `statusline`: sessions here and refusals today, for the person (H2).
/// Exits 0 with the unavailable line when the coordinator cannot answer.
pub(crate) fn status_line(
    state_dir: &Path,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    use langspan::person::status_line::{DEADLINE_RANGE_MS, DEFAULT_DEADLINE_MS, run_for_output};
    let started = Instant::now();
    let root = options.remove("--root").map(PathBuf::from);
    let width = options
        .remove("--width")
        .map(|v| v.parse::<usize>())
        .transpose()
        .map_err(|_| "--width needs a non-negative integer")?
        .or_else(|| {
            std::env::var("COLUMNS")
                .ok()?
                .parse()
                .ok()
                .filter(|n| *n > 0)
        });
    let deadline_ms = number(options, "--deadline-ms", DEFAULT_DEADLINE_MS)?;
    no_unused_options(options)?;
    if !DEADLINE_RANGE_MS.contains(&deadline_ms) {
        return Err(format!(
            "--deadline-ms must be between {} and {}",
            DEADLINE_RANGE_MS.start(),
            DEADLINE_RANGE_MS.end()
        )
        .into());
    }
    let answer = run_for_output(
        state_dir,
        root,
        Duration::from_millis(deadline_ms),
        started,
        json,
    );
    if json {
        println!("{}", answer.json());
    } else {
        println!("{}", answer.text_at(width));
    }
    Ok(0)
}

/// `count`: refusals in one local month, read from the event log (H5).
/// The coordinator being down is an error (exit 1); no earlier figure is
/// shown instead.
pub(crate) fn refusal_count(
    state_dir: &Path,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    use langspan::person::count;
    let month = count::month(
        options.remove("--month").as_deref(),
        langspan::store::wall_now_ms(),
    )?;
    no_unused_options(options)?;
    let answer = count::ask(state_dir, month, count::day_starts(month)?)?;
    print_output(&answer, json, |a| a.text(&month.label()))?;
    Ok(0)
}

/// `git-trouble WORKSPACE [--weeks N]`: the weekly Git counts of the
/// workspace's checkout and the trouble agents' shells met (issue #83). The
/// coordinator being down is an error.
pub(crate) fn git_trouble(
    state_dir: &Path,
    workspace: &str,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    use langspan::person::git_trouble as trouble;
    let weeks = number(options, "--weeks", u64::from(trouble::DEFAULT_WEEKS))?;
    let weeks = u32::try_from(weeks)
        .ok()
        .filter(|w| (1..=trouble::MAX_WEEKS).contains(w))
        .ok_or_else(|| format!("--weeks is 1 to {}; got {weeks}", trouble::MAX_WEEKS))?;
    no_unused_options(options)?;
    let live = trouble::ask_live(state_dir, workspace)?;
    let root = langspan::checks::landing::workspace_root(state_dir, workspace)?;
    let now_s = i64::try_from(langspan::store::wall_now_ms() / 1000)?;
    let (weeks, coverage) =
        trouble::history(&root, weeks, now_s, Instant::now() + trouble::LOG_TIMEOUT)?;
    let baseline = trouble::Baseline {
        weeks,
        live,
        coverage,
    };
    if json {
        println!("{}", serde_json::to_string(&baseline)?);
    } else {
        print!("{}", trouble::text(&baseline));
    }
    Ok(0)
}

/// `briefing stats WORKSPACE`: which briefed files ended sessions used, read
/// from the event log (issue #43). The coordinator being down is an error.
pub(crate) fn briefing_stats(
    state_dir: &Path,
    workspace: &str,
    options: &BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    no_unused_options(options)?;
    let stats = langspan::person::briefing_stats::ask(state_dir, workspace)?;
    print_output(&stats, json, langspan::person::briefing_stats::text)?;
    Ok(0)
}

/// `events verify`: recompute the event log's hash chain, read-only, without
/// the coordinator (J9). Exits 1 when the chain is broken.
pub(crate) fn events_verify(
    state_dir: &Path,
    options: &BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    no_unused_options(options)?;
    let verdict = langspan::store::chain::verify(&state_dir.join("state.sqlite3"))
        .map_err(|error| format!("could not verify the event log: {error}"))?;
    print_output(&verdict, json, |v| v.text())?;
    Ok(u8::from(!verdict.ok))
}

/// `replay [--at SEQ] [--session ID]`: what the coordinator held at an
/// event, rebuilt read-only from the log without the coordinator (J9).
pub(crate) fn replay(
    state_dir: &Path,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    let at = options
        .remove("--at")
        .map(|at| {
            at.parse::<u64>()
                .map_err(|_| format!("--at takes an event's sequence number, not {at:?}"))
        })
        .transpose()?;
    let session = options.remove("--session");
    no_unused_options(options)?;
    let (at, state) = langspan::store::rebuild::state_at(&state_dir.join("state.sqlite3"), at)
        .map_err(|error| format!("could not replay the event log: {error}"))?;
    let told = langspan::cli::replay::Told::of(&state, at, session.as_deref())?;
    print_output(&told, json, |t| t.text())?;
    Ok(0)
}

/// `conformance adapter` and `conformance run VECTORS -- ADAPTER...`: the
/// protocol's scenario vectors replayed against a coordinator behind an
/// adapter, and the reference coordinator as one (issue #631). No daemon.
/// `run` exits 1 when a vector fails.
pub(crate) fn conformance(
    words: &[&str],
    adapter: &[String],
    options: &BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    use langspan::cli::conformance;
    /// How long the suite waits for one answer, and for the adapter to exit
    /// once its input ends.
    const ANSWER_TIMEOUT: Duration = Duration::from_secs(10);
    no_unused_options(options)?;
    let vectors = match words {
        ["adapter"] if adapter.is_empty() => {
            conformance::adapter(std::io::stdin().lock(), std::io::stdout().lock())?;
            return Ok(0);
        }
        ["run", vectors] => vectors,
        _ => {
            return Err(
                "usage: langspan conformance run VECTORS -- ADAPTER [ARG...], or langspan conformance adapter"
                    .into(),
            );
        }
    };
    let verdicts = conformance::run(Path::new(vectors), adapter, ANSWER_TIMEOUT)?;
    print_output(&verdicts, json, |v| conformance::text(v))?;
    Ok(u8::from(verdicts.iter().any(|v| v.failure.is_some())))
}

/// `tokens --onto BRANCH [--days N] [--root DIR]`: Claude Code tokens per
/// merged change by local day, from the transcripts in the Claude Code
/// folder (`CLAUDE_CONFIG_DIR`, else `~/.claude`) and the branch's history
/// (#493). Reads only; no daemon.
pub(crate) fn tokens(
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    use langspan::person::tokens;
    let onto = options
        .remove("--onto")
        .ok_or("`tokens` needs --onto BRANCH, the branch changes merge onto")?;
    let days = number(options, "--days", tokens::DEFAULT_DAYS as u64)?;
    if !(1..=tokens::MAX_DAYS as u64).contains(&days) {
        return Err(format!("--days must be 1 to {}", tokens::MAX_DAYS).into());
    }
    let root = root_dir(options)?;
    no_unused_options(options)?;
    let claude = langspan::install::user_install::detect::UserHome::new(None)?
        .files(langspan::install::Vendor::ClaudeCode)
        .config_dir;
    let trend = tokens::measure(
        &claude,
        &root,
        &onto,
        days as i64,
        langspan::store::wall_now_ms(),
    )?;
    print_output(&trend, json, |t| t.text())?;
    Ok(0)
}

/// `notify on|off|status [--sound on|off]`: desktop notices (H3). Writes
/// only `notify` and `notify_sound` in `config.json`; the daemon reads them
/// at each notice.
pub(crate) fn notify(
    state_dir: &Path,
    action: &str,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    use langspan::person::notify;
    let sound = match options.remove("--sound").as_deref() {
        None => None,
        Some("on") => Some(true),
        Some("off") => Some(false),
        Some(other) => return Err(format!("--sound takes on or off, not {other:?}").into()),
    };
    no_unused_options(options)?;
    let (on, sound) = match (action, sound) {
        ("on" | "off", sound) => notify::configure(state_dir, action == "on", sound)?,
        ("status", None) => notify::configured(state_dir)?,
        ("status", Some(_)) => {
            return Err("--sound is valid with `notify on` and `notify off`".into());
        }
        _ => return Err(format!("notify takes on, off or status, not {action:?}").into()),
    };
    let found = notify::find(std::env::var_os("PATH").as_deref());
    if json {
        let notifier = found.as_ref().map(|(program, path)| {
            serde_json::json!({"name": program.name(), "path": path.to_string_lossy()})
        });
        println!(
            "{}",
            serde_json::json!({"notify": on, "notify_sound": sound, "notifier": notifier})
        );
        return Ok(0);
    }
    let word = |on: bool| if on { "on" } else { "off" };
    println!("notices: {}\nsound: {}", word(on), word(sound));
    match &found {
        Some((program, path)) => println!("notifier: {} ({})", program.name(), path.display()),
        None => println!(
            "notifier: none found (no {} on PATH); no notice can be shown",
            notify::Program::here().name()
        ),
    }
    Ok(0)
}

/// `websocket token|revoke NAME`: a client token for the opt-in loopback
/// WebSocket (issue #653). The token is printed once; only its digest is
/// kept, and the coordinator reads the list again at each handshake.
pub(crate) fn websocket(
    state_dir: &Path,
    action: &str,
    name: &str,
    options: &BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    no_unused_options(options)?;
    if action == "token" {
        let token = langspan::daemon::issue_token(state_dir, name)?;
        if json {
            println!("{}", serde_json::json!({"client": name, "token": token}));
        } else {
            println!(
                "token for {name}: {token}\nOffer it as the WebSocket subprotocol langspan.token.TOKEN beside langspan.v1. It is shown only now; `langspan websocket token {name}` replaces it."
            );
        }
        return Ok(0);
    }
    let revoked = langspan::daemon::revoke_token(state_dir, name)?;
    if json {
        println!(
            "{}",
            serde_json::json!({"client": name, "revoked": revoked})
        );
    } else if revoked {
        println!("revoked the token for {name}");
    } else {
        println!("{name} had no token");
    }
    Ok(0)
}

/// `adopt SESSION`: take over an ended session's uncommitted lines (issue
/// #161). The adopting session is `--session`, or the one running this
/// command through its shell tool.
pub(crate) fn adopt(
    state_dir: &Path,
    from: &str,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    let root = root_dir(options)?;
    let session = options.remove("--session");
    let request_id = options.remove("--request-id");
    no_unused_options(options)?;
    let session = resolve_session(state_dir, &root, session)?;
    let request_id = request_id.unwrap_or_else(|| unique("adopt", &[&session, from]));
    let deadline = Instant::now() + Duration::from_secs(30);
    let report =
        langspan::ownership::adopt::adopt(state_dir, &request_id, &session, from, deadline)?;
    print_output(&report, json, |r| r.text())?;
    Ok(0)
}

/// `status --mine`: this session's uncommitted lines, read-only (issue #40).
pub(crate) fn status_mine(
    state_dir: &Path,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    let root = root_dir(options)?;
    let session = options.remove("--session");
    no_unused_options(options)?;
    let session = resolve_session(state_dir, &root, session)?;
    let status = langspan::ownership::commit::status_mine(state_dir, &root, &session)?;
    print_output(&status, json, |s| s.text())?;
    Ok(0)
}

/// `demo`: a real refusal in a temporary workspace, with no agent.
pub(crate) fn demo(options: &BTreeMap<String, String>, json: bool) -> Result<u8, langspan::Error> {
    if json {
        return Err("--json is not valid for `demo`".into());
    }
    if options.contains_key("--state-dir") {
        return Err(
            "`demo` uses a temporary state directory of its own; leave out --state-dir".into(),
        );
    }
    no_unused_options(options)?;
    let executable = std::env::current_exe()?;
    langspan::cli::run_demo(&executable, &mut std::io::stdout().lock())?;
    Ok(0)
}
