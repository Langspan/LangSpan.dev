//! The commands answered on this machine without a daemon request:
//! `commit --mine`, `status --mine`, `adopt`, `statusline`, `count`,
//! `events verify`, `replay`, `conformance`, `notify` and `demo`.

use crate::check::unique;
use crate::flags::number;
use langspan::cli::options::no_unused_options;
use std::{collections::BTreeMap, path::PathBuf};

/// `commit --mine [PATH...]`: commit only this session's own changes (ADR
/// 0026), or only those of the named files (issue #685).
pub(crate) fn commit_mine(
    state_dir: &std::path::Path,
    paths: &[&str],
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    if options.remove("--mine").is_none() {
        return Err(
            "`commit` needs --mine: langspan commit --mine -m MESSAGE [--adopt SESSION] [--same-task] [--session ID] [--root DIR] [PATH...]"
                .into(),
        );
    }
    let paths: Vec<String> = paths.iter().map(|path| (*path).to_owned()).collect();
    let message = options
        .remove("--message")
        .ok_or("a commit message is required: -m MESSAGE")?;
    let root = match options.remove("--root") {
        Some(root) => PathBuf::from(root),
        None => std::env::current_dir()?,
    };
    let session = options.remove("--session");
    let adopt = options.remove("--adopt");
    let same_task = options.remove("--same-task").is_some();
    no_unused_options(options)?;
    let session = match session {
        Some(session) => session,
        None => langspan::commit::running_session(state_dir, &root)?,
    };
    // Issue #729: an ended session's lines are made this session's first.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let mut adopted = Vec::new();
    if let Some(from) = &adopt {
        let request_id = unique("adopt", &[&session, from]);
        adopted.push(langspan::adopt::adopt(
            state_dir,
            &request_id,
            &session,
            from,
            deadline,
        )?);
    }
    if same_task {
        adopted.extend(langspan::adopt::adopt_same_task(
            state_dir, &root, &session, deadline,
        )?);
    }
    let report = langspan::commit::commit_mine(state_dir, &root, &session, &message, &paths)?;
    if json {
        let mut value = serde_json::to_value(&report)?;
        if !adopted.is_empty() {
            value["adopted"] = serde_json::to_value(&adopted)?;
        }
        println!("{value}");
    } else {
        for adoption in &adopted {
            println!("{}", adoption.text());
        }
        println!("{}", report.text());
    }
    Ok(report.exit_code())
}

/// `commit --mine` and `git-hook`: the commands about commits in a shared checkout.
pub(crate) fn git(
    state_dir: &std::path::Path,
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

/// `git-hook install|remove [--apply]` and `git-hook run pre-commit`: the Git
/// `pre-commit` hook that holds a commit made outside an agent shell once
/// (roadmap B8).
pub(crate) fn git_hook(
    state_dir: &std::path::Path,
    words: &[&str],
    apply: bool,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    use langspan::commit::git_hook::{HOLD_EXIT, Verdict, install, pre_commit, remove};
    let root = match options.remove("--root") {
        Some(root) => PathBuf::from(root),
        None => std::env::current_dir()?,
    };
    no_unused_options(options)?;
    let change = match words {
        ["git-hook", "install"] => {
            let binary = std::env::current_exe()?;
            let state_dir = std::path::absolute(state_dir)?;
            (install(&root, &binary, &state_dir, apply)?, true)
        }
        ["git-hook", "remove"] => (remove(&root, apply)?, false),
        ["git-hook", "run", "pre-commit"] => {
            // Never an error: a check that cannot run lets the commit through.
            return Ok(match pre_commit(state_dir, &root) {
                Verdict::Pass(note) => {
                    if let Some(note) = note {
                        eprintln!("{note}");
                    }
                    0
                }
                Verdict::Hold(message) => {
                    eprintln!("{message}");
                    HOLD_EXIT
                }
            });
        }
        _ => {
            return Err(
                "usage: langspan git-hook install|remove [--root DIR] [--apply], or git-hook run pre-commit"
                    .into(),
            );
        }
    };
    let (change, install) = change;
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
        println!("{}", change.text(install));
    }
    Ok(0)
}

/// `statusline`: sessions here and refusals today, for the person (H2).
/// Exits 0 with the unavailable line when the coordinator cannot answer.
pub(crate) fn status_line(
    state_dir: &std::path::Path,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    use langspan::status_line::{DEADLINE_RANGE_MS, DEFAULT_DEADLINE_MS, run};
    let started = std::time::Instant::now();
    let root = options.remove("--root").map(PathBuf::from);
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
    let answer = run(
        state_dir,
        root,
        std::time::Duration::from_millis(deadline_ms),
        started,
    );
    if json {
        println!("{}", answer.json());
    } else {
        println!("{}", answer.text());
    }
    Ok(0)
}

/// `count`: refusals in one local month, read from the event log (H5).
/// The coordinator being down is an error (exit 1); no earlier figure is
/// shown instead.
pub(crate) fn refusal_count(
    state_dir: &std::path::Path,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    use langspan::count;
    let month = count::month(
        options.remove("--month").as_deref(),
        langspan::store::wall_now_ms(),
    )?;
    no_unused_options(options)?;
    let answer = count::ask(state_dir, month, count::day_starts(month)?)?;
    if json {
        println!("{}", serde_json::to_string(&answer)?);
    } else {
        println!("{}", answer.text(&month.label()));
    }
    Ok(0)
}

/// `git-trouble WORKSPACE [--weeks N]`: the weekly Git counts of the
/// workspace's checkout and the trouble agents' shells met (issue #83). The
/// coordinator being down is an error.
pub(crate) fn git_trouble(
    state_dir: &std::path::Path,
    workspace: &str,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    use langspan::git_trouble as trouble;
    let weeks = number(options, "--weeks", u64::from(trouble::DEFAULT_WEEKS))?;
    let weeks = u32::try_from(weeks)
        .ok()
        .filter(|weeks| (1..=trouble::MAX_WEEKS).contains(weeks))
        .ok_or_else(|| format!("--weeks is 1 to {}; got {weeks}", trouble::MAX_WEEKS))?;
    no_unused_options(options)?;
    let live = trouble::ask_live(state_dir, workspace)?;
    let root = langspan::landing::workspace_root(state_dir, workspace)?;
    let now_s = i64::try_from(langspan::store::wall_now_ms() / 1000)?;
    let deadline = std::time::Instant::now() + trouble::LOG_TIMEOUT;
    let (weeks, coverage) = trouble::history(&root, weeks, now_s, deadline)?;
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
    state_dir: &std::path::Path,
    workspace: &str,
    options: &BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    no_unused_options(options)?;
    let stats = langspan::briefing_stats::ask(state_dir, workspace)?;
    if json {
        println!("{}", serde_json::to_string(&stats)?);
    } else {
        println!("{}", langspan::briefing_stats::text(&stats));
    }
    Ok(0)
}

/// `events verify`: recompute the event log's hash chain, read-only, without
/// the coordinator (J9). Exits 1 when the chain is broken.
pub(crate) fn events_verify(
    state_dir: &std::path::Path,
    options: &BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    no_unused_options(options)?;
    let verdict = langspan::store::chain::verify(&state_dir.join("state.sqlite3"))
        .map_err(|error| format!("could not verify the event log: {error}"))?;
    if json {
        println!("{}", serde_json::to_string(&verdict)?);
    } else {
        println!("{}", verdict.text());
    }
    Ok(if verdict.ok { 0 } else { 1 })
}

/// `replay [--at SEQ] [--session ID]`: what the coordinator held at an
/// event, rebuilt read-only from the log without the coordinator (J9).
pub(crate) fn replay(
    state_dir: &std::path::Path,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    let at = match options.remove("--at") {
        Some(at) => Some(
            at.parse::<u64>()
                .map_err(|_| format!("--at takes an event's sequence number, not {at:?}"))?,
        ),
        None => None,
    };
    let session = options.remove("--session");
    no_unused_options(options)?;
    let (at, state) = langspan::store::rebuild::state_at(&state_dir.join("state.sqlite3"), at)
        .map_err(|error| format!("could not replay the event log: {error}"))?;
    let told = langspan::cli::replay::Told::of(&state, at, session.as_deref())?;
    if json {
        println!("{}", serde_json::to_string(&told)?);
    } else {
        println!("{}", told.text());
    }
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
    let verdicts = conformance::run(
        std::path::Path::new(vectors),
        adapter,
        conformance::ANSWER_TIMEOUT,
    )?;
    if json {
        println!("{}", serde_json::to_string(&verdicts)?);
    } else {
        println!("{}", conformance::text(&verdicts));
    }
    Ok(u8::from(
        verdicts.iter().any(|verdict| verdict.failure.is_some()),
    ))
}

/// `tokens --onto BRANCH [--days N] [--root DIR]`: Claude Code tokens per
/// merged change by local day, from the transcripts in the Claude Code
/// folder (`CLAUDE_CONFIG_DIR`, else `~/.claude`) and the branch's history
/// (#493). Reads only; no daemon.
pub(crate) fn tokens(
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    use langspan::tokens;
    let onto = options
        .remove("--onto")
        .ok_or("`tokens` needs --onto BRANCH, the branch changes merge onto")?;
    let days = number(options, "--days", tokens::DEFAULT_DAYS as u64)?;
    if !(1..=tokens::MAX_DAYS as u64).contains(&days) {
        return Err(format!("--days must be 1 to {}", tokens::MAX_DAYS).into());
    }
    let root = match options.remove("--root") {
        Some(root) => PathBuf::from(root),
        None => std::env::current_dir()?,
    };
    no_unused_options(options)?;
    let claude = langspan::install::detect::UserHome::new(None)?
        .files(langspan::install::Vendor::ClaudeCode)
        .config_dir;
    let trend = tokens::measure(
        &claude,
        &root,
        &onto,
        days as i64,
        langspan::store::wall_now_ms(),
    )?;
    if json {
        println!("{}", serde_json::to_string(&trend)?);
    } else {
        println!("{}", trend.text());
    }
    Ok(0)
}

/// `notify on|off|status [--sound on|off]`: desktop notices (H3). Writes
/// only `notify` and `notify_sound` in `config.json`; the daemon reads them
/// at each notice.
pub(crate) fn notify(
    state_dir: &std::path::Path,
    action: &str,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    use langspan::notify;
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
    let program = notify::Program::here().name();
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
    println!("notices: {}", word(on));
    println!("sound: {}", word(sound));
    match &found {
        Some((program, path)) => println!("notifier: {} ({})", program.name(), path.display()),
        None => println!("notifier: none found (no {program} on PATH); no notice can be shown"),
    }
    Ok(0)
}

/// `websocket token|revoke NAME`: a client token for the opt-in loopback
/// WebSocket (issue #653). The token is printed once; only its digest is
/// kept, and the coordinator reads the list again at each handshake.
pub(crate) fn websocket(
    state_dir: &std::path::Path,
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
            println!("token for {name}: {token}");
            println!(
                "Offer it as the WebSocket subprotocol langspan.token.TOKEN beside langspan.v1. It is shown only now; `langspan websocket token {name}` replaces it."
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
    state_dir: &std::path::Path,
    from: &str,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    let root = match options.remove("--root") {
        Some(root) => PathBuf::from(root),
        None => std::env::current_dir()?,
    };
    let session = options.remove("--session");
    let request_id = options.remove("--request-id");
    no_unused_options(options)?;
    let session = match session {
        Some(session) => session,
        None => langspan::commit::running_session(state_dir, &root)?,
    };
    let request_id = request_id.unwrap_or_else(|| unique("adopt", &[&session, from]));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let report = langspan::adopt::adopt(state_dir, &request_id, &session, from, deadline)?;
    if json {
        println!("{}", serde_json::to_string(&report)?);
    } else {
        println!("{}", report.text());
    }
    Ok(0)
}

/// `status --mine`: this session's uncommitted lines, read-only (issue #40).
pub(crate) fn status_mine(
    state_dir: &std::path::Path,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    let root = match options.remove("--root") {
        Some(root) => PathBuf::from(root),
        None => std::env::current_dir()?,
    };
    let session = options.remove("--session");
    no_unused_options(options)?;
    let session = match session {
        Some(session) => session,
        None => langspan::commit::running_session(state_dir, &root)?,
    };
    let status = langspan::commit::status_mine(state_dir, &root, &session)?;
    if json {
        println!("{}", serde_json::to_string(&status)?);
    } else {
        println!("{}", status.text());
    }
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
    let mut stdout = std::io::stdout().lock();
    langspan::demo::run(&executable, &mut stdout)?;
    Ok(0)
}
