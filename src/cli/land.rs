//! `langspan integrate check`, `land`, `ship`, `land-queue` and
//! `land-cancel`.

use crate::check::{check_name, unique};
use crate::flags::number;
use langspan::cli::options::no_unused_options;
use langspan::cli::render::{
    print_combined, print_conflict, print_inconclusive, print_not_rewritten, print_notes,
    print_renames, print_replay_conflict,
};
use std::collections::BTreeMap;

/// `integrate check` and `land`: the shared operations in
/// `langspan::landing`, with their results printed for a person. Without
/// `--onto`, `land` takes commits and the repository's gate instead.
pub(crate) fn integrate(
    state_dir: &std::path::Path,
    workspace: &str,
    branches: &[&str],
    landing: Option<bool>,
    command: &[String],
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    use langspan::checks::landing::{self, Check, Integrated, Target};
    use langspan_core::CheckResult;
    if landing.is_some() && !options.contains_key("--onto") && command.is_empty() {
        return land_commits(state_dir, &[&[workspace], branches].concat(), options, json);
    }
    let name = check_name(options)?;
    let onto = options
        .remove("--onto")
        .ok_or("--onto BRANCH is required: the branch the work is to be integrated into")?;
    let remote = options
        .remove("--remote")
        .unwrap_or_else(|| "origin".into());
    let timeout_s = number(options, "--timeout-s", 1800)?;
    let session = options.remove("--session");
    let request_id = options.remove("--request-id").unwrap_or_else(|| {
        unique(
            if landing.is_some() { "land" } else { "check" },
            &[workspace, &name],
        )
    });
    let check_again = options.remove("--check-again").is_some();
    let shape = langspan::checks::integrate::Shape {
        rebase: options.remove("--rebase").is_some(),
        adapt_renames: options.remove("--adapt-renames").is_some(),
    };
    let symbols = options.remove("--symbols").is_some();
    if landing.is_some() && symbols {
        return Err("--symbols is valid only for `integrate check`".into());
    }
    if landing.is_none() && options.contains_key("--wait-s") {
        return Err("--wait-s is valid only for `land`".into());
    }
    let wait_s = number(options, "--wait-s", landing::DEFAULT_WAIT_S)?;
    no_unused_options(options)?;
    let target = Target {
        workspace_id: workspace.into(),
        remote: remote.clone(),
        onto: onto.clone(),
        name: name.clone(),
        branches: branches.iter().map(|branch| (*branch).to_owned()).collect(),
        shape,
    };
    let check = Check {
        argv: command.to_vec(),
        timeout_s,
        symbols,
        log: None,
        baseline: false,
    };
    let Some(apply) = landing else {
        if check_again {
            return Err("--check-again is valid only for `land`".into());
        }
        if command.is_empty() {
            return Err("give the check command after --, for example: -- cargo test".into());
        }
        let report = landing::integrate_check(state_dir, &request_id, &target, &check)?;
        if json {
            println!("{}", serde_json::to_string(&report)?);
            return Ok(report.exit_code());
        }
        match &report {
            Integrated::NotCombinable {
                branch,
                commit,
                paths,
                conflicts,
                ..
            } => {
                print_replay_conflict(commit.as_deref());
                print_conflict(branch, paths, conflicts, &onto, &remote)
            }
            Integrated::NotAdapted {
                branch,
                reason,
                notes,
                ..
            } => print_not_rewritten(false, branch, reason, notes),
            Integrated::NotRebased {
                branch,
                reason,
                notes,
                ..
            } => print_not_rewritten(true, branch, reason, notes),
            Integrated::Checked {
                target_oid,
                combined,
                check,
                inconclusive,
                ..
            } => {
                print_combined(&target, target_oid, combined);
                match check.result {
                    CheckResult::Passed {} => {
                        println!("{name} passed on the combined tree {}.", combined.tree)
                    }
                    CheckResult::Failed { exit_code } => println!(
                        "{name} failed (exit {exit_code}) on the combined tree {}.",
                        combined.tree
                    ),
                    CheckResult::Inconclusive {} => print_inconclusive(&name, inconclusive),
                }
                if let Some(found) = &check.symbol_findings {
                    println!("Definition findings (found by name; advisory):");
                    let lines = langspan::checks::definition_lines(found);
                    if lines.is_empty() {
                        println!(
                            "- none in the {} changed files indexed",
                            found.files_indexed
                        );
                    }
                    for line in lines {
                        println!("- {line}");
                    }
                }
            }
        }
        return Ok(report.exit_code());
    };
    if check_again == command.is_empty() {
        return Err(if check_again {
            "--check-again needs the check command after --, for example: -- cargo test"
        } else {
            "land runs nothing unless --check-again is given; run `langspan integrate check` first"
        }
        .into());
    }
    let report = landing::land(
        state_dir,
        &request_id,
        &target,
        apply,
        check_again.then_some(&check),
        session.as_deref(),
        wait_s,
    )?;
    if json {
        println!("{}", serde_json::to_string(&report)?);
        return Ok(report.exit_code());
    }
    print_landed_and_rerun(&report, &target, wait_s, Some(&request_id));
    Ok(report.exit_code())
}

/// A landing held while the integration branch is red (issue #739): why,
/// what it waits for, and the line that lets a fix through.
fn print_line_stopped(report: &langspan::checks::landing::Landed, remote: &str, onto: &str) {
    let langspan::checks::landing::Landed::LineStopped {
        red,
        undeclared,
        fix_line,
        queued,
        ..
    } = report
    else {
        return;
    };
    println!(
        "Held: {remote}/{onto} is red. The newest promotion's checks failed at {red}, so only a commit that fixes it lands; nothing was pushed."
    );
    if *queued {
        println!(
            "Queued: {} will land, in order, when a promotion of {onto} passes, and your session is told how it ended on its next turn. Take your next task; there is nothing to wait for.",
            undeclared.join(", ")
        );
    } else {
        println!(
            "Not declared as a fix: {}. They land once a promotion of {onto} passes (`langspan promote` records it); land again then.",
            undeclared.join(", ")
        );
    }
    println!(
        "If a commit fixes the failure, add the line `{fix_line}` to its message and land it now."
    );
}

fn print_landed_and_rerun(
    report: &langspan::checks::landing::Landed,
    target: &langspan::checks::landing::Target,
    wait_s: u64,
    direct_request: Option<&str>,
) {
    print_landed(report, target, wait_s);
    if direct_request.is_some()
        && matches!(report, langspan::checks::landing::Landed::Landed { .. })
    {
        println!("Your local branches were not changed.");
    }
    if !matches!(
        report,
        langspan::checks::landing::Landed::PushedNotRecorded { .. }
    ) {
        return;
    }
    match direct_request {
        Some(id) => println!(
            "Run the same `langspan land` command again with --request-id {id} to record it without pushing again; with a new request ID it finds nothing to land."
        ),
        None => {
            println!("Running this landing again does not push again: it finds nothing to land.")
        }
    }
}

/// A landing's result for a person, for both forms of `land`.
fn print_landed(
    report: &langspan::checks::landing::Landed,
    target: &langspan::checks::landing::Target,
    wait_s: u64,
) {
    use langspan::checks::landing::Landed;
    use langspan_core::CheckResult;
    let (workspace, onto, remote, name, branches) = (
        &target.workspace_id,
        &target.onto,
        &target.remote,
        &target.name,
        &target.branches,
    );
    let attempts = |attempts: &[langspan_core::LandingAttempt]| {
        if attempts.len() > 1 {
            println!(
                "{} attempts: {onto:?} moved while landing, and the result was combined again each time.",
                attempts.len()
            );
        }
    };
    match &report {
        Landed::StateDiskFloor { reason } => println!("Not landed: {reason}"),
        Landed::Busy {
            reason,
            holder,
            held_ms,
            waiting,
            ..
        } => {
            use langspan::checks::landing::Unavailable;
            let held = match (holder, held_ms) {
                (Some(holder), Some(held_ms)) => format!(
                    "another landing is in progress by {} onto {remote}/{onto} (turn {}, held for {} s)",
                    holder
                        .session_id
                        .as_deref()
                        .map_or("a terminal".to_owned(), |session| format!(
                            "session {session}"
                        )),
                    holder.turn_id,
                    held_ms / 1000
                ),
                _ => format!("the push turn for {remote}/{onto} is free"),
            };
            let line = match waiting.len() {
                0 => String::new(),
                n => format!("; {n} landing(s) wait in line"),
            };
            println!(
                "Not landed: {}. Nothing was fetched or pushed.",
                match reason {
                    Unavailable::TurnHeld | Unavailable::OthersWaiting => format!(
                        "{held}{line}, and this landing was asked not to wait (--wait-s 0); try again when it ends"
                    ),
                    Unavailable::QueueFull =>
                        format!("{held}{line}: the line is full; try again when it is shorter"),
                    Unavailable::TimedOut => format!(
                        "waited {wait_s} s for the push turn, as long as --wait-s allows; {held}{line}"
                    ),
                    Unavailable::Cancelled => format!(
                        "this landing was canceled while it waited for the push turn (or it stopped asking for longer than 15 s); {held}{line}"
                    ),
                }
            );
        }
        Landed::NotCombinable {
            branch,
            commit,
            paths,
            conflicts,
            attempts: tried,
            ..
        } => {
            attempts(tried);
            print_replay_conflict(commit.as_deref());
            print_conflict(branch, paths, conflicts, onto, remote)
        }
        Landed::NotAdapted {
            branch,
            reason,
            notes,
            attempts: tried,
            ..
        } => {
            attempts(tried);
            print_not_rewritten(false, branch, reason, notes);
        }
        Landed::NotRebased {
            branch,
            reason,
            notes,
            attempts: tried,
            ..
        } => {
            attempts(tried);
            print_not_rewritten(true, branch, reason, notes);
        }
        Landed::NothingToLand { .. } => println!(
            "Nothing to land: {remote}/{onto} already contains these branches, or their changes."
        ),
        Landed::LineStopped { .. } => print_line_stopped(report, remote, onto),
        Landed::NotReady {
            target_oid,
            combined,
            reason,
            moved,
            attempts: tried,
            ..
        } => {
            attempts(tried);
            print_combined(target, target_oid, combined);
            if *moved {
                println!(
                    "Not landed: {onto:?} moved during the landing, and the new combined tree has no passing check."
                );
            }
            println!("Not ready to land: {reason}.");
            println!(
                "Run: langspan integrate check {workspace} --onto {onto} --name {name} {} -- <command>",
                branches.join(" ")
            );
            println!("Or land with --check-again -- <command> to check each new combined tree.");
        }
        Landed::CheckFailed {
            combined,
            check,
            inconclusive,
            attempts: tried,
            notes,
        } => {
            attempts(tried);
            print_notes(notes);
            println!(
                "Not landed: {name} {} on the combined tree {}.",
                match check.result {
                    CheckResult::Failed { exit_code } => format!("failed (exit {exit_code})"),
                    _ => "was inconclusive".into(),
                },
                combined.tree
            );
            if check.result == (CheckResult::Inconclusive {}) {
                print_inconclusive(name, inconclusive);
            }
        }
        Landed::Ready {
            target_oid,
            combined,
            check,
            ..
        } => {
            print_combined(target, target_oid, combined);
            println!(
                "Ready: check {:?} ({}) passed on exactly this tree.",
                check.name, check.check_id
            );
            println!(
                "Dry run; nothing was pushed. Run the same command with --apply to push {} to {remote}/{onto}.",
                combined.commit
            );
        }
        Landed::Landed {
            landing,
            attempts: tried,
            renames,
            notes,
            waited_ms,
            replayed,
            unfinished_push,
        } => {
            attempts(tried);
            if *waited_ms >= 1000 {
                println!("Waited {} s in line for the push turn.", waited_ms / 1000);
            }
            print_renames(renames);
            print_notes(notes);
            if *replayed {
                println!("This request had already landed.");
            }
            if let Some(error) = unfinished_push {
                println!(
                    "The push did not finish ({error}), but {remote}/{onto} is at the pushed commit afterwards: it was pushed."
                );
            }
            println!(
                "Landed {} on {remote}/{onto}, on check {} for exactly its tree.",
                landing.commit_oid, landing.check_id
            );
        }
        Landed::Refused {
            attempts: tried, ..
        } => {
            attempts(tried);
            println!(
                "Not landed: {remote} refused the push, and {onto:?} had not moved. A hook, a permission or a protection rule refused it; this is not retried."
            );
        }
        Landed::GaveUp { attempts: tried } => println!(
            "Not landed: {onto:?} moved under each of {} attempts. Nothing was forced; try again later.",
            tried.len()
        ),
        Landed::PushedNotRecorded {
            combined,
            check_id,
            error,
            verify,
            attempts: tried,
            ..
        } => {
            attempts(tried);
            println!(
                "Pushed {} to {remote}/{onto} on check {check_id}, but LangSpan could not record the landing: {error}.",
                combined.commit
            );
            println!(
                "The remote branch changed; LangSpan's log does not show it. Verify with: {verify} (expect {}).",
                combined.commit
            );
        }
        Landed::NotPushed {
            target_oid,
            combined,
            error,
            attempts: tried,
            ..
        } => {
            attempts(tried);
            println!(
                "Not landed: the push of {} to {remote}/{onto} did not finish ({error}), and {onto:?} is still at {target_oid} on {remote}: nothing was pushed. This is not retried; a pre-push hook or the remote may be hanging.",
                combined.commit
            );
        }
        Landed::PushUnknown {
            target_oid,
            combined,
            error,
            remote_oid,
            verify,
            attempts: tried,
            ..
        } => {
            attempts(tried);
            println!(
                "The push of {} to {remote}/{onto} did not finish: {error}. Whether the remote branch changed is not known.",
                combined.commit
            );
            if let Some(now) = remote_oid {
                println!(
                    "Afterwards {onto:?} on {remote} is at {now}, neither the pushed commit nor the earlier tip: someone else pushed to it meanwhile."
                );
            }
            println!(
                "Check with: {verify}. {} means it landed and LangSpan has not recorded it; {target_oid} means nothing was pushed.",
                combined.commit
            );
        }
    }
}

/// Refuse `commits` when they build on an unlanded commit that isn't named,
/// whoever made it (issue #1884, owner decision of 20 December 2026); under
/// `submit`, warn instead.
fn unnamed_parents(
    state_dir: &std::path::Path,
    root: &std::path::Path,
    commits: &[String],
    submit: bool,
) -> Result<(), langspan::Error> {
    if commits.is_empty() {
        return Ok(());
    }
    let parents = langspan::checks::landing::gate::unnamed_parents(state_dir, root, commits)
        .unwrap_or_default();
    if parents.is_empty() {
        return Ok(());
    }
    let lines: Vec<String> = parents
        .iter()
        .map(|(line, maker)| match maker {
            Some(maker) => format!("{line} (by {maker})"),
            None => format!("{line} (no session recorded making it)"),
        })
        .collect();
    let lines = lines.join("; ");
    if submit {
        eprintln!(
            "langspan land: not landing {} unlanded commit(s) the named ones build on: {lines}. Their changes stay out until they land, and the gate tests the result without them.",
            parents.len()
        );
        return Ok(());
    }
    let shas: Vec<&str> = parents
        .iter()
        .filter_map(|(line, _)| line.split_whitespace().next())
        .collect();
    Err(format!(
        "{} builds on {} unlanded commit(s) not named here: {lines}. Landing without them would leave their changes out, and the gate would test the result without them. Name them too, oldest first: `langspan land {} {}`; or pass --alone to land only the named commits.",
        commits.join(" "),
        parents.len(),
        shas.join(" "),
        commits.join(" ")
    )
    .into())
}

/// `land [COMMIT...]` without `--onto`: the operation in
/// `langspan::checks::landing::gate`, the gate's real error first when it fails.
pub(crate) fn land_commits(
    state_dir: &std::path::Path,
    commits: &[&str],
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    use langspan::checks::landing::{self, gate};
    let root = match options.remove("--root") {
        Some(root) => std::path::PathBuf::from(root),
        None => std::env::current_dir()?,
    };
    let session = options.remove("--session");
    let submit = options.remove("--submit").is_some();
    let alone = options.remove("--alone").is_some();
    let ready = options.remove("--ready").is_some();
    if submit && (options.contains_key("--wait-s") || options.contains_key("--request-id")) {
        return Err(
            "--submit uses the producer and commit IDs for retries and waits in the background"
                .into(),
        );
    }
    if ready && (submit || alone) {
        return Err("--ready lands every ready handoff with the named commits in one batch; it goes without --alone and --submit".into());
    }
    let wait_s = number(options, "--wait-s", landing::DEFAULT_WAIT_S)?;
    let request_id = options
        .remove("--request-id")
        .unwrap_or_else(|| unique("land", commits));
    no_unused_options(options)?;
    let session =
        session.or_else(|| langspan::ownership::commit::running_session(state_dir, &root).ok());
    let commits: Vec<String> = commits.iter().map(|commit| (*commit).to_owned()).collect();
    if ready {
        let lead = session.as_deref().ok_or(
            "--ready needs the ID of the session the commits were handed off to (--session ID)",
        )?;
        return land_ready(
            state_dir,
            &root,
            (&request_id, &commits, lead),
            wait_s,
            json,
        );
    }
    if !alone {
        unnamed_parents(state_dir, &root, &commits, submit)?;
        if !submit
            && let Some(code) = others_ready(state_dir, &root, &commits, session.as_deref(), json)?
        {
            return Ok(code);
        }
    }
    if submit {
        let session = session
            .as_deref()
            .ok_or("submit requires the producer's --session ID")?;
        let receipt = gate::submit(state_dir, &root, session, &commits)?;
        if json {
            println!("{}", serde_json::json!({"receipt": receipt}));
        } else {
            println!("Landing submission receipt: {}", receipt.display());
        }
        return Ok(0);
    }
    let result = gate::land_commits(
        state_dir,
        &root,
        &request_id,
        &commits,
        session.as_deref(),
        wait_s,
    )?;
    let code = result.landing.exit_code();
    let realigned = realigned(&root, &result);
    if json {
        println!("{}", serde_json::to_string(&result)?);
        return Ok(code);
    }
    if commits.is_empty() && result.picked.is_empty() {
        println!(
            "No unlanded `commit --mine` commit of this session's is on HEAD; name the commits to land."
        );
    }
    print_gated(&result, realigned.as_deref(), wait_s);
    Ok(code)
}

/// The full IDs of `commits` in the checkout at `root`; one that is not a
/// commit is left out.
fn full_ids(root: &std::path::Path, commits: &[String]) -> Vec<String> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    commits
        .iter()
        .filter_map(|commit| {
            let spec = format!("{commit}^{{commit}}");
            let out = langspan::git::output(root, &["rev-parse", "--verify", &spec], deadline, 128);
            Some(String::from_utf8_lossy(&out.ok()?).trim().to_owned())
        })
        .collect()
}

/// The `ready` list of `--json`.
fn ready_json(ready: &[(String, String, String)]) -> serde_json::Value {
    ready
        .iter()
        .map(|(commit, short, session)| {
            serde_json::json!({"commit": commit, "short": short, "session": session})
        })
        .collect()
}

/// Issue #1936, owner decision of 21 December 2026: a landing that would
/// leave other sessions' ready handoffs for a later gate run is refused,
/// naming them and the command that lands them all in one run. `Some` is
/// the exit code of a `--json` refusal.
fn others_ready(
    state_dir: &std::path::Path,
    root: &std::path::Path,
    commits: &[String],
    session: Option<&str>,
    json: bool,
) -> Result<Option<u8>, langspan::Error> {
    let Some(lead) = session else {
        return Ok(None);
    };
    let named = full_ids(root, commits);
    let ready: Vec<_> = langspan::checks::landing::gate::handed_off(state_dir, root, lead)
        .unwrap_or_default()
        .into_iter()
        .filter(|(commit, _, _)| !named.contains(commit))
        .collect();
    if ready.is_empty() {
        return Ok(None);
    }
    let lines: Vec<String> = ready
        .iter()
        .map(|(_, short, session)| format!("{short} (from {session})"))
        .collect();
    let command = ["langspan land"]
        .into_iter()
        .chain(commits.iter().map(String::as_str))
        .chain(["--ready"])
        .collect::<Vec<_>>()
        .join(" ");
    let mine = if commits.is_empty() {
        "this session's own commits"
    } else {
        "the named commits"
    };
    let reason = format!(
        "{} other commit(s) handed off to this session are ready to land: {}. Landing without them leaves them for a gate run of their own. Land them together in one gate run: `{command}`; or pass --alone to land only {mine}.",
        ready.len(),
        lines.join(", ")
    );
    if !json {
        return Err(reason.into());
    }
    println!(
        "{}",
        serde_json::json!({"result": "refused", "reason": reason, "ready": ready_json(&ready)})
    );
    Ok(Some(1))
}

/// `land [COMMIT...] --ready` (issue #1936): the commits other sessions
/// handed off to `lead` that are ready, and the named ones, in one batch.
fn land_ready(
    state_dir: &std::path::Path,
    root: &std::path::Path,
    (request_id, own, lead): (&str, &[String], &str),
    wait_s: u64,
    json: bool,
) -> Result<u8, langspan::Error> {
    use langspan::checks::landing::gate as ready;
    let named = full_ids(root, own);
    let handed: Vec<_> = ready::handed_off(state_dir, root, lead)?
        .into_iter()
        .filter(|(commit, _, _)| !named.contains(commit))
        .collect();
    if handed.is_empty() && own.is_empty() {
        if json {
            println!("{}", serde_json::json!({"ready": [], "landings": []}));
        } else {
            println!("Nothing handed off to this session is ready to land.");
        }
        return Ok(0);
    }
    let all: Vec<String> = handed
        .iter()
        .map(|(commit, _, _)| commit.clone())
        .chain(named)
        .collect();
    unnamed_parents(state_dir, root, &all, false)?;
    let landed = ready::land_ready(
        state_dir,
        root,
        request_id,
        (&handed, own, Some(lead)),
        wait_s,
    )?;
    let code = landed
        .iter()
        .map(|(_, result)| result.as_ref().map_or(1, |r| r.landing.exit_code()))
        .find(|code| *code != 0)
        .unwrap_or(0);
    let realigned: Vec<Option<String>> = landed
        .iter()
        .map(|(_, result)| result.as_ref().ok().and_then(|r| realigned(root, r)))
        .collect();
    if json {
        let landings: Vec<serde_json::Value> = landed
            .iter()
            .map(|(commits, result)| match result {
                Ok(result) => serde_json::json!({"commits": commits, "landing": result}),
                Err(error) => serde_json::json!({"commits": commits, "error": error.to_string()}),
            })
            .collect();
        println!(
            "{}",
            serde_json::json!({"ready": ready_json(&handed), "landings": landings})
        );
        return Ok(code);
    }
    let lines: Vec<String> = handed
        .iter()
        .map(|(_, short, session)| format!("{short} (from {session})"))
        .collect();
    println!(
        "Landing {} handed-off commit(s) in one batch: {}.",
        handed.len(),
        lines.join(", ")
    );
    for ((commits, result), realigned) in landed.iter().zip(&realigned) {
        println!("{}:", commits.join(" "));
        match result {
            Ok(result) => print_gated(result, realigned.as_deref(), wait_s),
            Err(error) => println!("Not landed: {error}"),
        }
    }
    Ok(code)
}

/// After a landing: the local branch moved to it when the trees match.
fn realigned(
    root: &std::path::Path,
    result: &langspan::checks::landing::gate::GatedLanding,
) -> Option<String> {
    match &result.landing {
        langspan::checks::landing::Landed::Landed { landing, .. } => realign(root, landing),
        _ => None,
    }
}

/// A gated landing's result for a person, the gate's real error first.
fn print_gated(
    result: &langspan::checks::landing::gate::GatedLanding,
    realigned: Option<&str>,
    wait_s: u64,
) {
    use langspan::checks::landing::{self, Landed, gate::AfterLand};
    let config = &result.config;
    let target = landing::Target {
        workspace_id: String::new(),
        remote: config.remote.clone(),
        onto: config.onto.clone(),
        name: "land-gate".into(),
        branches: result.picked.clone(),
        shape: langspan::checks::integrate::Shape::default(),
    };
    let (remote, onto) = (&config.remote, &config.onto);
    for line in &result.first_errors {
        println!("{line}");
    }
    for test in &result.quarantined {
        println!("Quarantined failure: {test}");
    }
    print_landed_and_rerun(&result.landing, &target, wait_s, None);
    let numbers = |issues: &[u64]| {
        let issues: Vec<String> = issues.iter().map(|issue| format!("#{issue}")).collect();
        issues.join(", ")
    };
    match &result.landing {
        Landed::Landed { landing, .. } => {
            println!(
                "LANDED {} on {remote}/{onto}: {} commit(s), the gate passed on exactly its tree.",
                landing.commit_oid, result.commits
            );
            if let Some(realigned) = realigned {
                println!("{realigned}");
            }
            if !result.closed.is_empty() {
                println!(
                    "Closed {}, which these commits fix.",
                    numbers(&result.closed)
                );
            }
            if !result.not_closed.is_empty() {
                println!(
                    "Not closed: {}. The close_issue command failed or was not run for them; its output is in {}. Close them yourself.",
                    numbers(&result.not_closed),
                    result.log.display()
                );
            }
            match &result.promotion {
                Some(AfterLand::Following { log }) => println!(
                    "Promotion follows in the background: it merges what waits on {onto} into the default branch once its checks pass, then merges back and promotes what landed meanwhile. Its output is in {}.",
                    log.display()
                ),
                Some(AfterLand::NotPromoted { error }) => println!(
                    "Not promoted: {error}. The landing stands; run `langspan promote --merge`."
                ),
                None => {}
            }
        }
        Landed::CheckFailed { .. } => println!(
            "Nothing was pushed. The gate `{}` did not pass on top of {remote}/{onto}; its whole output is in {}. Fix it here, commit with --mine and land again.",
            landing::command_line(&config.gate),
            result.log.display()
        ),
        Landed::NotCombinable { .. } | Landed::NotRebased { .. } => println!(
            "Nothing was pushed. Edit those files here so your change fits {remote}/{onto}, commit with --mine and land again."
        ),
        _ => {}
    }
}

/// `promote [--merge] [--dry-run]`: the operation in
/// `langspan::checks::landing::promote`, its result printed for a person.
pub(crate) fn promote(
    state_dir: &std::path::Path,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    use langspan::checks::landing::promote;
    let root = match options.remove("--root") {
        Some(root) => std::path::PathBuf::from(root),
        None => std::env::current_dir()?,
    };
    let merge = options.remove("--merge").is_some();
    let dry_run = options.remove("--dry-run").is_some();
    let follow = options.remove("--follow").is_some();
    no_unused_options(options)?;
    if [merge, dry_run, follow]
        .iter()
        .filter(|&&flag| flag)
        .count()
        > 1
    {
        return Err("give one of --merge, --dry-run or --follow".into());
    }
    if follow {
        let followed = langspan::checks::landing::follow::follow(state_dir, &root)?;
        let code = followed
            .runs
            .last()
            .map_or(0, |promotion| promotion.exit_code());
        if json {
            println!("{}", serde_json::to_string(&followed)?);
        } else {
            if followed.handed_over {
                println!("Another follower runs for this checkout; it was told to promote again.");
            }
            for promotion in &followed.runs {
                print_promotion(promotion);
            }
            if let (Some(stopped), Some(next)) = (&followed.stopped, &followed.next) {
                println!("The follower stopped: {stopped}. Next: {next}.");
            }
        }
        return match followed.stopped {
            Some(stopped) if followed.failed => Err(stopped.into()),
            _ => Ok(code),
        };
    }
    let promotion = promote::promote(state_dir, &root, merge, dry_run)?;
    let code = promotion.exit_code();
    if json {
        println!("{}", serde_json::to_string(&promotion)?);
        return Ok(code);
    }
    print_promotion(&promotion);
    Ok(code)
}

/// The commit a promotion checked is the open pull request's, which is not
/// always the tip of `onto`.
fn green_line(onto: &str, head: &str) -> String {
    format!("Promoting {head}, the open pull request's commit; {onto} is green: landings are open.")
}

/// What `promote` found and did, for a person.
fn print_promotion(promotion: &langspan::checks::landing::promote::Promotion) {
    use langspan::checks::landing::promote::{Line, MergedBack, Promoted};
    let (onto, into) = (&promotion.onto, &promotion.into);
    match &promotion.merged_back {
        Some(MergedBack::Merged { commit, main }) => {
            println!("Merged {into} at {main} into {onto} as {commit}.")
        }
        Some(MergedBack::Conflict { main, paths }) => println!(
            "Not merged back: {into} at {main} conflicts with {onto} in {}, which neither side's content settles; nothing was pushed. Merge {into} into {onto} by hand, then promote again.",
            paths.join(", ")
        ),
        Some(MergedBack::GateFailed { commit, main, log }) => println!(
            "Not merged back: the gate failed on {commit}, the merge of {into} at {main} into {onto}; nothing was pushed, so {onto} stays as it was. Its output is in {log}. Fix {onto} for {into}'s changes, then promote again."
        ),
        Some(MergedBack::NotNow { reason }) => {
            println!(
                "{into} was not merged into {onto} this time: {reason}. The next promote tries again."
            )
        }
        None => {}
    }
    let fixes: Vec<String> = promotion.fixes.iter().map(|n| format!("#{n}")).collect();
    let what = format!(
        "{} change(s) from {onto} into {into}{}",
        promotion.changes,
        if fixes.is_empty() {
            String::new()
        } else {
            format!(", fixing {}", fixes.join(", "))
        }
    );
    if let Some(reason) = &promotion.admission_hold {
        println!("{reason}");
    }
    match &promotion.result {
        Promoted::AdmissionHeld => {}
        Promoted::NothingToPromote => {
            println!("{into} already has every change on {onto}; no pull request is needed.")
        }
        Promoted::DryRun { title, body } => println!("Would open or update: {title}\n\n{body}"),
        Promoted::Opened { url } => println!("Opened {url}: {what}."),
        Promoted::Updated { url, changed } => println!(
            "{} {url}: {what}.",
            if *changed {
                "Updated"
            } else {
                "Already current:"
            }
        ),
        Promoted::MergeRequested { url, checks } => println!(
            "Asked GitHub to merge {url} at {}: all {checks} check(s) passed on it. {what}; {into}'s own rules decide when it merges.",
            promotion.head
        ),
        Promoted::Queued { url } => {
            println!("GitHub queued {url} for {into} at {}.", promotion.head)
        }
        Promoted::AutoMergeRequested { url, checks } => println!(
            "Asked GitHub to merge {url} at {} once its required check(s) pass: {} still running. {what}.",
            promotion.head,
            checks.join(", ")
        ),
        Promoted::ChecksPending { url, checks } => println!(
            "Not merged: {url} has check(s) not finished: {}. Run promote --merge again once they pass.",
            checks.join(", ")
        ),
        Promoted::ChecksFailed { url, checks } => println!(
            "Not merged: check(s) on {url} did not pass: {}. Fix {onto}, land the fix, and promote again.",
            checks.join(", ")
        ),
        Promoted::HeadNotCurrent {
            url,
            pull_request_head,
        } => println!(
            "Not merged: {url} is at {pull_request_head}, not {onto}'s {}; GitHub has not caught up. Run promote --merge again.",
            promotion.head
        ),
        Promoted::RepairPending {
            url,
            failed_head,
            check,
            reason,
        } => {
            let pull = url
                .as_deref()
                .map(|u| format!(" ({u})"))
                .unwrap_or_default();
            println!("Repair pending: {check} failed on {failed_head}{pull}; {reason}.");
        }
    }
    let batch = &promotion.batch;
    if let (Some(oldest), Some(age_s)) = (&batch.oldest, batch.oldest_age_s) {
        let age = match age_s / 60 {
            minutes @ 0..120 => format!("{minutes} min"),
            minutes => format!("{} h", minutes / 60),
        };
        println!(
            "Batch: {} landing(s); the oldest, {oldest}, landed {age} ago.",
            promotion.changes
        );
    }
    if batch.over {
        println!(
            "Large batch: {} landings is over max_batch {} in .langspan/land.json. Promote as soon as {onto} is green (`langspan promote --merge`), so fewer landings wait together.",
            promotion.changes, batch.max_batch
        );
    }
    let head = &promotion.head;
    match &promotion.line {
        Some(Line::Red { fix_line }) => println!(
            "Line stopped: {onto} is red at {head}. `langspan land` now holds every commit without the line `{fix_line}`, until a promotion passes."
        ),
        Some(Line::Green) => println!("{}", green_line(onto, head)),
        Some(Line::NotRecorded { error }) => println!(
            "Not recorded for `langspan land`, which doesn't know whether {onto} is red: {error}"
        ),
        None => {}
    }
    if let Some(repair) = &promotion.repair {
        let where_at = repair
            .location
            .as_deref()
            .map(|loc| format!(" at {loc}"))
            .unwrap_or_default();
        let job_link = repair
            .job_url
            .as_deref()
            .map(|url| format!(" ({url})"))
            .unwrap_or_default();
        println!(
            "Repair routing ({}, {}): {} on {}{job_link}{where_at}; log data: {:?}.",
            repair.kind, repair.routed_to, repair.job, repair.candidate, repair.diagnostic
        );
        if let Some(reason) = &repair.fallback_reason {
            println!("Owner fallback: {reason}.");
        }
        if let Some(status) = &repair.focused_check {
            println!("Focused repair check: {status}.");
        }
        println!("Next: {}", repair.next_step);
    }
}

fn read_ship_pr(
    sync: bool,
    options: &mut BTreeMap<String, String>,
) -> Result<Option<(String, String, Option<String>)>, langspan::Error> {
    use std::io::Read;
    const MAX_BODY_BYTES: u64 = 1 << 20;
    let open_pr = options.remove("--pr").is_some();
    let title = options.remove("--title");
    let body_file = options.remove("--body-file");
    let base = options.remove("--base");
    let has_pr_option = open_pr || title.is_some() || body_file.is_some() || base.is_some();
    if sync && has_pr_option {
        return Err(
            "ship --sync does not open or update a pull request; omit --pr, --title, --body-file and --base"
                .into(),
        );
    }
    if !open_pr {
        if has_pr_option {
            return Err("--title, --body-file and --base require --pr".into());
        }
        return Ok(None);
    }
    let title = title.ok_or("ship --pr requires --title TEXT")?;
    if title.trim().is_empty() {
        return Err("--title must not be empty".into());
    }
    if title.contains(['\n', '\r']) {
        return Err("--title must not contain a line break".into());
    }
    let body_path = body_file.ok_or("ship --pr requires --body-file FILE")?;
    let mut bytes = Vec::new();
    std::fs::File::open(&body_path)
        .and_then(|file| file.take(MAX_BODY_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("cannot read --body-file {body_path}: {e}"))?;
    if bytes.len() as u64 > MAX_BODY_BYTES {
        return Err(format!("--body-file {body_path} is over 1 MiB").into());
    }
    let body = String::from_utf8(bytes)
        .map_err(|_| format!("--body-file {body_path} must be UTF-8 text"))?;
    Ok(Some((title, body, base)))
}

fn print_ship_pr(pr: &Option<(u64, String, &'static str)>) {
    if let Some((number, url, action)) = pr {
        let verb = if *action == "created" {
            "Opened"
        } else {
            "Updated"
        };
        println!("{verb} pull request #{number}: {url}");
    }
}

/// `ship BRANCH COMMIT...` and `ship BRANCH --sync`: the operations in
/// `langspan::checks::integrate::ship`, with their results printed for a person.
pub(crate) fn ship(
    branch: &str,
    commits: &[&str],
    apply: bool,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    use langspan::checks::integrate::ship::{self, Shipped};
    if apply {
        return Err("ship has no dry run and takes no --apply: it pushes when run".into());
    }
    let remote = options
        .remove("--remote")
        .unwrap_or_else(|| "origin".into());
    let root = match options.remove("--root") {
        Some(root) => std::path::PathBuf::from(root),
        None => std::env::current_dir()?,
    };
    let sync = options.remove("--sync").is_some();
    let pr_request = read_ship_pr(sync, options)?;
    no_unused_options(options)?;
    let mut base = None;
    let report = if sync {
        if !commits.is_empty() {
            return Err(
                "ship --sync takes no commits: it merges the default branch into BRANCH".into(),
            );
        }
        base = langspan::checks::landing::squash_base::integration_branch_sync_base(
            &root, &remote, branch,
        );
        ship::sync(&root, &remote, branch, base.as_deref())?
    } else {
        let commits: Vec<String> = commits.iter().map(|commit| (*commit).to_owned()).collect();
        let pr_ref = pr_request
            .as_ref()
            .map(|(title, body, base)| (title.as_str(), body.as_str(), base.as_deref()));
        ship::ship(&root, &remote, branch, &commits, pr_ref)?
    };
    if json {
        println!("{}", serde_json::to_string(&report)?);
        return Ok(report.exit_code());
    }
    if let Some(base) = &base {
        println!(
            "Counted from {base}, the {branch} commit the last promotion carried, so what {branch} changed since is kept."
        );
    }
    match &report {
        Shipped::Pushed { commit, onto, .. } if sync => println!(
            "Merged {onto} into {remote}/{branch} at {commit}, a fast-forward. Your checkout was not changed."
        ),
        Shipped::Pushed {
            commit,
            onto,
            new_branch,
            commits,
            pr,
            ..
        } => {
            let kind = if *new_branch {
                format!("a new branch from {onto}")
            } else {
                "a fast-forward".into()
            };
            if pr.is_some() {
                println!(
                    "Shipped {commits} commit(s) to {remote}/{branch} at {commit} ({kind}). Your checkout was not changed."
                );
                print_ship_pr(pr);
            } else {
                println!(
                    "Shipped {commits} commit(s) to {remote}/{branch} at {commit} ({kind}). Your checkout was not changed. Open its pull request once with: gh pr create --head {branch}"
                );
            }
        }
        Shipped::NothingToShip { onto, .. } if sync => {
            println!("Nothing to merge: {remote}/{branch} already contains {onto}.")
        }
        Shipped::NothingToShip { onto, pr, .. } => {
            println!(
                "Nothing to ship: {onto} already has the changes of these commits. Nothing was pushed."
            );
            print_ship_pr(pr);
        }
        Shipped::Conflict {
            onto,
            commit,
            paths,
            ..
        } => {
            if sync {
                println!("Merging {onto} into {remote}/{branch} conflicts in:");
            } else {
                println!("{commit} does not apply cleanly onto {onto}. Conflicting paths:");
            }
            for path in paths {
                println!("  {path}");
            }
            println!(
                "Nothing was pushed. Edit those files in your checkout so your change fits, commit with `langspan commit --mine` and ship that commit too."
            );
        }
        Shipped::Refused { commit, said, .. } => println!(
            "{remote} refused the push of {commit} to {branch}: {said}. Nothing was forced. If the branch moved meanwhile, run ship again to build on its new tip."
        ),
    }
    Ok(report.exit_code())
}

/// `land-queue`: who holds the push turn and who waits for it.
/// `land-cancel`: take a waiting landing out of the line.
pub(crate) fn landing_queue(
    state_dir: &std::path::Path,
    workspace: &str,
    cancel: bool,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    let onto = options
        .remove("--onto")
        .ok_or("--onto BRANCH is required: the branch whose push turn is meant")?;
    if cancel {
        let ticket = options
            .remove("--request-id")
            .ok_or("--request-id ID is required: the request ID of the waiting landing")?;
        no_unused_options(options)?;
        let left = langspan::checks::landing::cancel(
            state_dir,
            workspace,
            &onto,
            &ticket,
            langspan_core::LeftQueue::Cancelled,
        )?;
        if json {
            println!("{}", serde_json::json!({ "ticket": ticket, "left": left }));
        } else if left {
            println!(
                "Landing {ticket} stopped waiting for the push turn of {onto:?}; it pushes nothing."
            );
        } else {
            println!(
                "Landing {ticket} was not waiting for the push turn of {onto:?}; nothing changed."
            );
        }
        return Ok(0);
    }
    no_unused_options(options)?;
    let view = langspan::checks::landing::queue(state_dir, workspace, &onto)?;
    if json {
        println!("{}", serde_json::to_string(&view)?);
        return Ok(0);
    }
    match (&view.holder, view.held_ms) {
        (Some(holder), Some(held_ms)) => println!(
            "The push turn of {onto:?} is held by landing {} ({}) for {} s.",
            holder.turn_id,
            holder
                .session_id
                .as_deref()
                .map_or("a terminal".to_owned(), |session| format!(
                    "session {session}"
                )),
            held_ms / 1000
        ),
        _ => println!("The push turn of {onto:?} is free."),
    }
    if view.waiting.is_empty() {
        println!("Nobody is waiting for it.");
    }
    for failure in &view.recent_failures {
        println!("Recent landing failure: {failure}");
    }
    for waiter in &view.waiting {
        println!(
            "  {}. landing {} ({}), waiting {} s, gives up in {} s",
            waiter.position,
            waiter.ticket,
            waiter
                .session_id
                .as_deref()
                .map_or("a terminal".to_owned(), |session| format!(
                    "session {session}"
                )),
            waiter.waited_ms / 1000,
            waiter.wait_left_ms / 1000
        );
    }
    Ok(0)
}

/// `catch-up`: bring the checkout's branch up to date with the integration
/// branch file by file (`langspan::checks::integrate::catch_up`), then tell the
/// sessions whose edits it merged into, or whose edits hold it back.
pub(crate) fn catch_up(
    state_dir: &std::path::Path,
    apply: bool,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    use langspan::checks::integrate::catch_up::{self, CaughtUp};
    if apply {
        return Err(
            "catch-up has no dry run and takes no --apply: it changes the checkout when run".into(),
        );
    }
    let remote = options
        .remove("--remote")
        .unwrap_or_else(|| "origin".into());
    let onto = options.remove("--onto");
    let root = match options.remove("--root") {
        Some(root) => std::path::PathBuf::from(root),
        None => std::env::current_dir()?,
    };
    let prefer = catch_up::Prefer {
        upstream: options.remove("--upstream-wins").is_some(),
    };
    let timeout_s = number(options, "--timeout-s", catch_up::DEFAULT_TIMEOUT_S)?;
    no_unused_options(options)?;
    if !(1..=catch_up::MAX_TIMEOUT_S).contains(&timeout_s) {
        return Err(format!(
            "catch-up --timeout-s takes 1 to {} seconds",
            catch_up::MAX_TIMEOUT_S
        )
        .into());
    }
    let timeout = std::time::Duration::from_secs(timeout_s);
    let caught = catch_up::catch_up(&root, &remote, onto.as_deref(), prefer, timeout)?;
    let told = catch_up::tell(state_dir, &root, &caught);
    if json {
        let mut value = serde_json::to_value(&caught)?;
        if let Some(object) = value.as_object_mut() {
            object.insert("told".into(), serde_json::json!(told.as_ref().ok()));
            let not_told = told.as_ref().err().map(ToString::to_string);
            object.insert("not_told".into(), serde_json::json!(not_told));
        }
        println!("{value}");
        return Ok(caught.exit_code());
    }
    let shown = |path: &str| -> String {
        path.chars()
            .map(|c| if c.is_control() { '?' } else { c })
            .collect()
    };
    match &caught {
        CaughtUp::UpToDate { branch, upstream } => {
            println!("{branch} already contains {upstream}; nothing was changed.")
        }
        CaughtUp::Moved {
            branch,
            upstream,
            commit,
            taken,
            merged,
        } => {
            println!(
                "Moved {branch} to {commit}, which contains {upstream}: {} file(s) taken, {} merged into uncommitted edits.",
                taken.len(),
                merged.len()
            );
            for path in merged {
                println!("  merged into an edit: {}", shown(path));
            }
        }
        CaughtUp::Waiting {
            branch,
            upstream,
            left,
            ..
        } => {
            println!(
                "{branch} was not brought up to date with {upstream}; nothing was written or moved, because of:"
            );
            for left in left {
                println!("  {}: {}", shown(&left.path), left.why.says());
            }
            println!("Run catch-up again once those are resolved.");
        }
        CaughtUp::Raced {
            branch, written, ..
        } => println!(
            "{branch} or a file it changes moved while catch-up ran, so {branch} was not moved{}. Run it again.",
            if *written {
                "; the files it changes already hold the new versions"
            } else {
                " and nothing was written"
            }
        ),
    }
    match told {
        Ok(told) if !told.is_empty() => println!(
            "Told {} session(s) editing those files: {}.",
            told.len(),
            told.join(", ")
        ),
        Ok(_) => {}
        Err(e) => println!("The sessions editing those files were not told: {e}."),
    }
    Ok(caught.exit_code())
}

/// After `land` (issue #1874): when the checked-out branch's tip has
/// exactly the landed commit's tree, move the branch to the landed commit,
/// guarded by its old tip. The working tree and index match both, so
/// nobody's uncommitted work changes. What happened, for the person.
fn realign(root: &std::path::Path, landing: &langspan_core::Landing) -> Option<String> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let git = |args: &[&str]| {
        let out = langspan::git::output(root, args, deadline, 4096).ok()?;
        Some(String::from_utf8_lossy(&out).trim().to_owned())
    };
    let branch = git(&["symbolic-ref", "-q", "HEAD"])?;
    let old = git(&["rev-parse", "--verify", "HEAD^{commit}"])?;
    let new = &landing.commit_oid;
    if &old == new {
        return None;
    }
    let short = branch.strip_prefix("refs/heads/").unwrap_or(&branch);
    let contains = ["merge-base", "--is-ancestor", new, &old];
    if langspan::git::output(root, &contains, deadline, 64).is_ok() {
        return Some(format!(
            "Your local {short} already contains the landed commit, so it was not moved."
        ));
    }
    if git(&["rev-parse", "--verify", "HEAD^{tree}"])? != landing.tree_oid {
        return Some(format!(
            "Your local {short} was not moved: its tree is not the landed commit's."
        ));
    }
    let message = "langspan land: the landed commit, with the same tree";
    match git(&["update-ref", "-m", message, &branch, new, &old]) {
        Some(_) => Some(format!(
            "Moved your local {short} from {old} to the landed commit {new}: the trees are the same, so the working tree and index did not change."
        )),
        None => Some(format!(
            "Your local {short} moved meanwhile and was not realigned. If its tree is still the landed commit's ({}), run: git update-ref {branch} {new} $(git rev-parse {branch})",
            landing.tree_oid
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::green_line;

    #[test]
    fn the_green_line_names_the_commit_it_checked_not_the_branch_tip() {
        let said = green_line("trunk", "abc1234");
        assert!(said.contains("abc1234"), "{said}");
        assert!(said.contains("open pull request's commit"), "{said}");
        assert!(!said.contains("trunk is green at"), "{said}");
    }
}
