//! The commands sent to the coordinator as one request, `request JSON`
//! included: the request each builds, its reply printed, and the exit code.

use crate::flags::{absolute_option, number, plan_units};
use langspan::cli::ask;
use langspan::cli::options::no_unused_options;
use langspan::cli::render::{print_human, print_project_hook_reruns};
use langspan::shell::sender::sign;
use langspan::{
    ipc::client,
    protocol::{Request, with_tripwire},
};
use langspan_core::{Command, Outcome};
use std::{collections::BTreeMap, path::PathBuf};

#[path = "task.rs"]
mod task;

pub(crate) mod owner_confirm {
    use langspan::protocol::{Request, Response};
    use langspan::shell::sender::Sender;
    use langspan_core::{Command, ErrorCode, Outcome};
    use std::io::{BufRead, IsTerminal, Write};

    pub(crate) fn again_if_confirmed(
        state_dir: &std::path::Path,
        request: &Request,
        words: &[&str],
        response: Response,
        send: impl FnOnce() -> Result<Response, langspan::Error>,
    ) -> Result<Response, langspan::Error> {
        again_asking_once(state_dir, request, words, &mut false, response, send)
    }

    pub(super) fn again_asking_once(
        state_dir: &std::path::Path,
        request: &Request,
        words: &[&str],
        confirmed: &mut bool,
        response: Response,
        send: impl FnOnce() -> Result<Response, langspan::Error>,
    ) -> Result<Response, langspan::Error> {
        let refused = matches!(&response.outcome, Outcome::Error { code, .. } if code == ErrorCode::OwnerGrantOff.as_str());
        let owner = || Sender::of(state_dir, state_dir, None, "").is_ok_and(|who| who.is_owner());
        if refused && !*confirmed && at_terminal() && owner() {
            *confirmed = ask(
                &request.command,
                words,
                &mut std::io::stdin().lock(),
                &mut std::io::stderr(),
            )?;
        }
        if refused && *confirmed {
            return langspan::daemon::with_owner_confirmation(state_dir, request, send);
        }
        Ok(response)
    }

    fn at_terminal() -> bool {
        std::io::stdin().is_terminal()
            && std::io::stdout().is_terminal()
            && std::io::stderr().is_terminal()
    }

    pub(super) fn ask(
        command: &Command,
        words: &[&str],
        input: &mut impl BufRead,
        output: &mut impl Write,
    ) -> Result<bool, langspan::Error> {
        let Some(effect) = langspan_core::owner_grant_effect(command) else {
            return Ok(false);
        };
        let dry_run = matches!(command, Command::WorkspaceRemove { apply: false, .. });
        let note = if dry_run {
            " This is a dry run: it only shows what would end."
        } else {
            ""
        };
        write!(
            output,
            "`langspan {}` {effect}, so it needs the owner's own action.{note}\n\
             If you are an agent, don't answer this for the owner.\n\
             Type yes to confirm it this once as the owner: ",
            words.join(" ")
        )?;
        output.flush()?;
        let mut answer = String::new();
        input.read_line(&mut answer)?;
        let confirmed = answer.trim() == "yes";
        if !confirmed {
            writeln!(output, "Not confirmed; nothing was changed.")?;
        }
        Ok(confirmed)
    }

    #[cfg(test)]
    mod tests {
        use super::ask;
        use langspan_core::Command;

        fn asked(command: &Command, typed: &str) -> (bool, String) {
            let mut output = Vec::new();
            let confirmed = ask(
                command,
                &["workspace", "remove", "app", "--apply"],
                &mut typed.as_bytes(),
                &mut output,
            )
            .unwrap();
            (confirmed, String::from_utf8(output).unwrap())
        }

        #[test]
        fn only_a_typed_yes_confirms_and_the_prompt_names_what_ends() {
            let remove = Command::WorkspaceRemove {
                workspace_id: "app".into(),
                apply: true,
            };
            let (confirmed, prompt) = asked(&remove, "yes\n");
            assert!(confirmed, "{prompt}");
            assert_eq!(
                prompt,
                "`langspan workspace remove app --apply` ends a workspace's sessions, notes and messages, so it needs the owner's own action.\nIf you are an agent, don't answer this for the owner.\nType yes to confirm it this once as the owner: "
            );
            for typed in ["", "\n", "y\n", "no\n", "YES please\n"] {
                let (confirmed, said) = asked(&remove, typed);
                assert!(!confirmed, "{typed:?}");
                assert!(
                    said.ends_with("Not confirmed; nothing was changed.\n"),
                    "{said}"
                );
            }
        }

        #[test]
        fn a_coordination_command_is_never_asked_about() {
            let (confirmed, prompt) = asked(&Command::Status, "yes\n");
            assert!(!confirmed);
            assert_eq!(prompt, "");
        }
    }
}

fn admit(
    session: &str,
    paths: &[&str],
    options: &mut BTreeMap<String, String>,
) -> Result<Command, langspan::Error> {
    Ok(Command::Admit {
        session_id: session.into(),
        paths: paths.iter().map(|p| (*p).into()).collect(),
        ttl_ms: options
            .remove("--ttl-ms")
            .as_deref()
            .unwrap_or("5000")
            .parse()
            .map_err(|_| "--ttl-ms must be an integer")?,
    })
}

fn request_id(
    options: &mut BTreeMap<String, String>,
    optional: bool,
) -> Result<String, langspan::Error> {
    match options.remove("--request-id") {
        Some(id) => Ok(id),
        None if optional => Ok("read".into()),
        None => {
            Err("mutation requires --request-id ID; reuse it only for an identical retry".into())
        }
    }
}

/// One coordinator request from the command's words and options, sent, its
/// reply printed, and the exit code it maps to.
pub(crate) fn request(
    state_dir: PathBuf,
    words: Vec<&str>,
    mut options: BTreeMap<String, String>,
    symbols: Vec<String>,
    tags: Vec<String>,
    apply: bool,
    json: bool,
) -> Result<u8, langspan::Error> {
    if let ["brief", session] = words.as_slice()
        && options.remove("--wait").is_some()
    {
        no_unused_options(&options)?;
        return langspan::cli::wait_for_assignment(&state_dir, session, json);
    }
    let mut enable_root: Option<String> = None;
    let mut request = if let ["request", body] = words.as_slice() {
        no_unused_options(&options)?;
        if body.len() >= langspan::protocol::MAX_FRAME_BYTES {
            return Err("request exceeds 64 KiB".into());
        }
        serde_json::from_str::<Request>(body)?
    } else {
        enable_root = if words.starts_with(&["remote", "enable"]) {
            options.remove("--root")
        } else {
            None
        };
        let command = match words.as_slice() {
            ["task", rest @ ..] => task::command(rest, &mut options)?,
            ["workspace", "add", id, root] => Command::WorkspaceRegister {
                workspace_id: (*id).into(),
                root: (*root).into(),
            },
            ["workspace", "list"] => Command::WorkspaceList {
                after: options.remove("--after"),
            },
            ["workspace", "move", id, root] => Command::WorkspaceMove {
                workspace_id: (*id).into(),
                root: std::path::absolute(root)?.to_string_lossy().into_owned(),
                switch: options.remove("--switch").is_some(),
            },
            ["workspace", "remove", id] => Command::WorkspaceRemove {
                workspace_id: (*id).into(),
                apply,
            },
            ["session", "start", id, workspace] => Command::SessionRegister {
                session_id: (*id).into(),
                workspace_id: (*workspace).into(),
                parent: None,
                headless: options.remove("--headless").is_some(),
            },
            ["session", "end", session] => Command::EndDeadSession {
                session_id: (*session).into(),
                ended_by: options.remove("--session").unwrap_or_default(),
            },
            ["session", "attach-pid", session, pid] => Command::ObserveSessionLiveness {
                session_id: (*session).into(),
                process: langspan::process::identify(
                    pid.parse().map_err(|_| "PID must be an unsigned integer")?,
                )?,
                status: langspan_core::LivenessStatus::Alive,
            },
            ["intent", "set", session, paths @ ..] if !paths.is_empty() => {
                intent_command(session, paths, &symbols, &mut options)?
            }
            ["intent", "end", session] => Command::IntentEnd {
                session_id: (*session).into(),
            },
            ["reserve", session, key, after @ ..] if after.len() <= 1 => Command::Reserve {
                session_id: (*session).into(),
                key: (*key).into(),
                after: after
                    .first()
                    .map(|n| n.parse())
                    .transpose()
                    .map_err(|_| "AFTER must be an unsigned integer, the highest number you see")?
                    .unwrap_or(0),
            },
            ["admit", session, paths @ ..] if !paths.is_empty() => {
                admit(session, paths, &mut options)?
            }
            ["claim", paths @ ..] if !paths.is_empty() => {
                if options.remove("--shared").is_some() {
                    let message =
                        "shared claims are not supported yet: LangSpan leases are exclusive";
                    if json {
                        println!("{}", serde_json::json!({"message":message}));
                    } else {
                        println!("{message}");
                    }
                    return Ok(2);
                }
                let session = options
                    .remove("--session")
                    .ok_or("claim requires --session ID")?;
                admit(&session, paths, &mut options)?
            }
            ["complete", session, lease] => Command::Complete {
                session_id: (*session).into(),
                lease_id: (*lease).into(),
            },
            ["brief", session] => Command::Brief {
                session_id: (*session).into(),
                max_peers: u32::try_from(number(&mut options, "--max-peers", 8)?)
                    .map_err(|_| "--max-peers is too large")?,
                deliver: false,
                mid_turn: false,
                left: Vec::new(),
                recent: options.remove("--recent").is_some(),
                recent_window_ms: None,
                mcp: false,
                changes_only: false,
                confirm: false,
                confirm_messages: false,
                confirm_inflight: false,
                remote_messages: true,
            },
            ["remote", "enable", workspace] => Command::RemoteEnable {
                workspace_id: (*workspace).into(),
                remote: options
                    .remove("--remote")
                    .unwrap_or_else(|| "origin".into()),
                participant: langspan::git::remote::participant_id(&state_dir)?,
                name: options
                    .remove("--name")
                    .ok_or("--name NAME is required: it is what teammates will see")?,
                share_task: match options.remove("--share-task").as_deref() {
                    None | Some("off") => false,
                    Some("on") => true,
                    Some(_) => return Err("--share-task must be on or off".into()),
                },
                publish_as_branch: options.remove("--publish-as-branch").is_some(),
                share_messages: match options.remove("--share-messages").as_deref() {
                    None | Some("off") => false,
                    Some("on") => true,
                    Some(_) => return Err("--share-messages must be on or off".into()),
                },
            },
            ["remote", "disable", workspace] => Command::RemoteDisable {
                workspace_id: (*workspace).into(),
            },
            ["remote", "outbox", workspace] => Command::RemoteOutbox {
                workspace_id: (*workspace).into(),
            },
            ["remote", "sent", workspace] => Command::RemoteSent {
                workspace_id: (*workspace).into(),
                limit: u32::try_from(number(&mut options, "--limit", 10)?)
                    .map_err(|_| "--limit is too large")?,
            },
            [
                "graph",
                query @ ("symbol" | "references" | "impact"),
                workspace,
                subject,
            ] => {
                let workspace_id: String = (*workspace).into();
                let limit = u32::try_from(number(&mut options, "--limit", 50)?)
                    .map_err(|_| "--limit is too large")?;
                match *query {
                    "symbol" => Command::GraphSymbol {
                        workspace_id,
                        name: (*subject).into(),
                        limit,
                        detail: options.remove("--detail").is_some(),
                        blind_in_scope: true,
                        rank: options.remove("--rank").is_some(),
                        session_id: options.remove("--session"),
                        renamed: options.remove("--renamed").is_some(),
                    },
                    "references" => Command::GraphReferences {
                        workspace_id,
                        name: (*subject).into(),
                        limit,
                        blind_in_scope: true,
                    },
                    _ => Command::GraphImpact {
                        workspace_id,
                        path: (*subject).into(),
                        limit,
                        blind_in_scope: true,
                        depth: u32::try_from(number(&mut options, "--depth", 1)?)
                            .map_err(|_| "--depth must be between 1 and 3")?,
                    },
                }
            }
            ["graph", "inflight", workspace] => Command::GraphInflight {
                workspace_id: (*workspace).into(),
            },
            ["graph", "path", workspace, from, to] => Command::GraphPath {
                workspace_id: (*workspace).into(),
                from: (*from).into(),
                to: (*to).into(),
                max_hops: u32::try_from(number(
                    &mut options,
                    "--max-hops",
                    langspan_core::DEFAULT_PATH_HOPS.into(),
                )?)
                .map_err(|_| "--max-hops must be between 1 and 6")?,
            },
            ["graph", "map", workspace] => Command::GraphMap {
                workspace_id: (*workspace).into(),
                depth: u32::try_from(number(&mut options, "--depth", 1)?)
                    .map_err(|_| "--depth must be between 1 and 3")?,
            },
            ["plan", workspace] => Command::PlanWork {
                workspace_id: (*workspace).into(),
                units: plan_units(&mut options)?,
            },
            ["graph", "export", workspace] => Command::GraphExport {
                workspace_id: (*workspace).into(),
                path: absolute_option(&mut options, "--out")?,
            },
            ["graph", "import", workspace] => Command::GraphImport {
                workspace_id: (*workspace).into(),
                path: absolute_option(&mut options, "--in")?,
                apply,
            },
            ["graph", "history", workspace, name] => {
                let path = options.remove("--path");
                Command::History {
                    workspace_id: (*workspace).into(),
                    name: (*name).into(),
                    path,
                    limit: u32::try_from(number(&mut options, "--limit", 10)?)
                        .map_err(|_| "--limit is too large")?,
                    before_seq: options
                        .remove("--before")
                        .map(|seq| seq.parse().map_err(|_| "--before must be an integer"))
                        .transpose()?,
                }
            }
            ["check-write", session, paths @ ..] if !paths.is_empty() => Command::CheckWrite {
                session_id: (*session).into(),
                paths: paths.iter().map(|path| (*path).into()).collect(),
                symbols: symbols.clone(),
            },
            ["graph", "blind-spots", workspace] => Command::GraphBlindSpots {
                workspace_id: (*workspace).into(),
                limit: u32::try_from(number(&mut options, "--limit", 50)?)
                    .map_err(|_| "--limit is too large")?,
            },
            ["collisions", workspace] => Command::Collisions {
                workspace_id: (*workspace).into(),
                open_only: options.remove("--open").is_some(),
            },
            ["collision", "resolve", workspace, id] => Command::CollisionResolve {
                workspace_id: (*workspace).into(),
                collision_id: (*id).into(),
                session_id: options.remove("--session"),
            },
            ["recall", workspace, query @ ..] if !query.is_empty() => {
                let path = options.remove("--path");
                Command::Recall {
                    workspace_id: (*workspace).into(),
                    query: query.join(" "),
                    path,
                    limit: u32::try_from(number(&mut options, "--limit", 10)?)
                        .map_err(|_| "--limit is too large")?,
                }
            }
            ["policy", workspace] => Command::Policy {
                workspace_id: (*workspace).into(),
            },
            ["policy", "set", workspace, case, policy] => Command::SetPolicy {
                workspace_id: (*workspace).into(),
                case: langspan_core::PolicyCase::parse(case).ok_or_else(|| {
                    format!(
                        "unknown case {case:?}; the cases are {}",
                        langspan_core::PolicyCase::ALL
                            .iter()
                            .map(|case| case.name())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                })?,
                policy: match *policy {
                    "refuse" => langspan_core::Policy::Refuse,
                    "wait" => langspan_core::Policy::Wait,
                    "advisory" => langspan_core::Policy::Advisory,
                    _ => return Err("the policy is refuse, wait or advisory".into()),
                },
                wait_ms: options
                    .remove("--wait-ms")
                    .map(|ms| {
                        ms.parse()
                            .map_err(|_| "--wait-ms must be an integer from 0 to 2000")
                    })
                    .transpose()?,
            },
            ["remember", workspace, text, paths @ ..] => {
                remember_command(workspace, text, paths, (&symbols, &tags), &mut options)
            }
            ["decide", workspace, text, paths @ ..] if !paths.is_empty() => {
                decide_command(workspace, text, paths, &mut options)?
            }
            ["decisions", workspace] => Command::Decisions {
                workspace_id: (*workspace).into(),
            },
            ["forget", workspace, note] => Command::Forget {
                workspace_id: (*workspace).into(),
                note_id: (*note).into(),
            },
            ["message", workspace, text, paths @ ..] => {
                message_command(workspace, text, paths, &mut options)?
            }
            ["handoff", session, text, paths @ ..] => Command::Handoff {
                session_id: (*session).into(),
                text: (*text).into(),
                paths: paths.iter().map(|path| (*path).into()).collect(),
            },
            ["ack", session, message] => Command::AckMessage {
                session_id: (*session).into(),
                message_id: (*message).into(),
                pushed: false,
            },
            ["messages", "show", workspace, message] => Command::ShowMessage {
                workspace_id: (*workspace).into(),
                message_id: (*message).into(),
            },
            ["messages", "status", workspace, message] => Command::MessageStatus {
                workspace_id: (*workspace).into(),
                from: options.remove("--from"),
                message_id: (*message != "last").then(|| (*message).into()),
            },
            ["messages", "retract", workspace, message] => Command::RetractMessage {
                workspace_id: (*workspace).into(),
                from: options.remove("--from"),
                message_id: (*message != "last").then(|| (*message).into()),
                sender_source: None,
            },
            ["status"] if options.remove("--all").is_some() => Command::StatusRecords {
                after: options.remove("--after"),
                page_bytes: None,
            },
            ["status"] => Command::Status,
            ["changes", workspace] => Command::Changes {
                workspace_id: (*workspace).into(),
                after: number(&mut options, "--after", 0)?,
                limit: u32::try_from(number(&mut options, "--limit", 100)?)
                    .map_err(|_| "--limit is too large")?,
            },
            ["compact"] => Command::Compact {
                keep_days: u32::try_from(number(&mut options, "--keep-days", 90)?)
                    .map_err(|_| "--keep-days is too large")?,
                apply,
            },
            ["events"] => Command::Events {
                after: options
                    .remove("--after")
                    .as_deref()
                    .unwrap_or("0")
                    .parse()
                    .map_err(|_| "--after must be an integer")?,
                limit: options
                    .remove("--limit")
                    .as_deref()
                    .unwrap_or("100")
                    .parse()
                    .map_err(|_| "--limit must be an integer")?,
            },
            _ => return Err("unknown or incomplete command; run `langspan --help`".into()),
        };
        let optional_id = matches!(
            command,
            Command::Status
                | Command::StatusRecords { .. }
                | Command::Events { .. }
                | Command::Changes { .. }
                | Command::RemoteOutbox { .. }
                | Command::RemoteSent { .. }
                | Command::GraphSymbol { .. }
                | Command::GraphReferences { .. }
                | Command::GraphImpact { .. }
                | Command::GraphBlindSpots { .. }
                | Command::GraphPath { .. }
                | Command::GraphMap { .. }
                | Command::PlanWork { .. }
                | Command::GraphInflight { .. }
                | Command::GraphExport { .. }
                | Command::GraphImport { .. }
                | Command::CheckWrite { .. }
                | Command::ShowMessage { .. }
                | Command::MessageStatus { .. }
                | Command::Recall { .. }
                | Command::Decisions { .. }
                | Command::Collisions { .. }
                | Command::Compact { .. }
                | Command::History { .. }
                | Command::Policy { .. }
                | Command::WorkspaceList { .. }
                | Command::TaskList { .. }
                | Command::WorkspaceRemove { apply: false, .. }
        );
        let request_id = request_id(&mut options, optional_id)?;
        no_unused_options(&options)?;
        Request::new(request_id, command)
    };
    let here = std::env::current_dir()?;
    sign(&state_dir, Some(&here), &mut request)?;
    if let (Command::RemoteEnable { workspace_id, .. }, Some(root)) =
        (&request.command, enable_root.as_ref())
    {
        let root = std::fs::canonicalize(root)
            .map_err(|e| format!("cannot resolve --root: {e}"))?
            .to_string_lossy()
            .into_owned();
        ask(
            &state_dir,
            langspan::hook::workspace_request_id(workspace_id, &root),
            Command::WorkspaceRegister {
                workspace_id: workspace_id.clone(),
                root,
            },
        )?;
    }
    let mut response = call(&state_dir, &request)?;
    if words.first() != Some(&"request") {
        response =
            owner_confirm::again_if_confirmed(&state_dir, &request, &words, response, || {
                call(&state_dir, &request)
            })?;
    }
    if let (
        Command::Brief { session_id, .. },
        Outcome::Briefing {
            briefing:
                langspan_core::Briefing {
                    recent: recent @ Some(_),
                    ..
                },
        },
    ) = (&request.command, &mut response.outcome)
    {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        if let Some(found) = recent.as_mut()
            && let Err(reason) =
                langspan::briefing::recent::confirm_left(&state_dir, session_id, found, deadline)
        {
            eprintln!("langspan: what changed recently is left out: {reason}");
            *recent = None;
        }
    }
    if json {
        let output = if words == ["status"] && matches!(request.command, Command::Status) {
            langspan::person::status_line::status_json(&state_dir, &response)?
        } else {
            response_json(&response)?
        };
        println!("{output}");
    } else {
        print_human(&response, &state_dir)?;
        if let Outcome::WorkspaceMoved {
            workspace,
            from_root,
            ..
        } = &response.outcome
        {
            print_project_hook_reruns(&state_dir, workspace, from_root);
        }
    }
    Ok(match response.outcome {
        Outcome::Error { .. } => 1,
        Outcome::Conflict { .. } => 2,
        Outcome::StaleBase { .. } | Outcome::UnreadLines { .. } => 4,
        Outcome::InterfaceHeld { .. } | Outcome::LeadWrite { .. } => 4,
        Outcome::Admitted { .. } if response.lease_valid != Some(true) => 3,
        _ => 0,
    })
}

pub(crate) fn prune(
    state_dir: &std::path::Path,
    apply: bool,
    json: bool,
) -> Result<u8, langspan::Error> {
    let (state, _) = client::status_from(state_dir, &["workspaces"])?;
    let gone = state.workspaces().values();
    let gone = gone.filter(|workspace| !std::path::Path::new(&workspace.root).is_dir());
    let here = std::env::current_dir()?;
    let (mut listed, mut confirmed, mut failed) = (Vec::new(), false, false);
    for workspace in gone {
        let (id, root) = (&workspace.workspace_id, &workspace.root);
        let mut refused = None;
        if apply {
            let request_id = format!(
                "prune-{}-{}-{}",
                std::process::id(),
                langspan::shell::now_ms(),
                listed.len()
            );
            let command = Command::WorkspaceRemove {
                workspace_id: id.clone(),
                apply,
            };
            let mut request = Request::new(request_id, command);
            sign(state_dir, Some(&here), &mut request)?;
            let send = || call(state_dir, &request);
            let answer = send()?;
            let answer = owner_confirm::again_asking_once(
                state_dir,
                &request,
                &["workspace", "prune", "--apply"],
                &mut confirmed,
                answer,
                send,
            )?;
            if let Outcome::Error { code, message } = answer.outcome {
                if code == langspan_core::ErrorCode::OwnerGrantOff.as_str() {
                    return Err(message.into());
                }
                refused = Some(message);
            }
        }
        failed |= refused.is_some();
        if !json {
            match (&refused, apply) {
                (Some(why), _) => println!("Kept {id}, {root:?}: {why}"),
                (None, true) => println!("Removed {id}, {root:?}"),
                (None, false) => println!("{id}, {root:?}"),
            }
        }
        listed.push(serde_json::json!({"workspace_id": id, "root": root,
            "removed": apply && refused.is_none(), "refused": refused}));
    }
    if json {
        println!(
            "{}",
            serde_json::json!({"applied": apply, "workspaces": listed})
        );
    } else if listed.is_empty() {
        println!("The folder of every workspace exists.");
    } else if !apply {
        println!(
            "The folders of these {} no longer exist. `langspan workspace prune --apply` removes them all, with their sessions, notes and messages. Keep one that moved with `langspan workspace move ID NEW_ROOT --request-id NEW_ID`.",
            listed.len()
        );
    }
    Ok(u8::from(failed))
}

fn response_json(response: &langspan::protocol::Response) -> Result<String, langspan::Error> {
    let mut value = serde_json::to_value(response)?;
    if matches!(&response.outcome, Outcome::Conflict { .. })
        && let Some(outcome) = value
            .get_mut("outcome")
            .and_then(serde_json::Value::as_object_mut)
    {
        outcome
            .entry("retry_after_ms")
            .or_insert_with(|| serde_json::json!(langspan_core::DEFAULT_WAIT_MS));
    }
    Ok(serde_json::to_string(&value)?)
}

fn call(
    state_dir: &std::path::Path,
    request: &Request,
) -> Result<langspan::protocol::Response, langspan::Error> {
    Ok(
        if matches!(
            request.command,
            Command::GraphExport { .. } | Command::GraphImport { .. }
        ) {
            client::call_until(
                state_dir,
                request,
                std::time::Instant::now() + std::time::Duration::from_secs(125),
            )?
        } else {
            client::call(state_dir, request)?
        },
    )
}

/// `intent set`: an `IntentPlan` when it names contracts (`--changes` and
/// `--reads`, comma-separated keys), else the plain `IntentSet`.
/// `decide WORKSPACE TEXT PATH… [--keep LINE]… [--avoid LINE]…` (issue
/// #30). The parser joins a repeated option's values with a line break,
/// which no line holds.
/// `message WORKSPACE TEXT [PATH...]` and its options.
fn message_command(
    workspace: &str,
    text: &str,
    paths: &[&str],
    options: &mut BTreeMap<String, String>,
) -> Result<Command, langspan::Error> {
    Ok(Command::SendMessage {
        workspace_id: workspace.into(),
        from: options.remove("--from"),
        sender_source: None,
        to: options.remove("--to"),
        text: text.into(),
        paths: paths.iter().map(|path| (*path).into()).collect(),
        to_paths: if options.remove("--to-path").is_some() {
            if paths.is_empty() {
                return Err("--to-path needs at least one PATH after the text".into());
            }
            paths.iter().map(|path| (*path).into()).collect()
        } else {
            Vec::new()
        },
        to_symbol: options
            .remove("--to-symbol")
            .map(langspan_core::ToSymbol::named),
        remote: match options.remove("--remote").as_deref() {
            None | Some("off") => false,
            Some("on") => true,
            Some(_) => return Err("--remote must be on or off".into()),
        },
        now: options.remove("--now").is_some(),
    })
}

fn remember_command(
    workspace: &str,
    text: &str,
    paths: &[&str],
    (symbols, tags): (&[String], &[String]),
    options: &mut BTreeMap<String, String>,
) -> Command {
    Command::Remember {
        workspace_id: workspace.into(),
        author: options.remove("--session"),
        text: text.into(),
        paths: paths.iter().map(|path| (*path).into()).collect(),
        symbol: symbols.first().cloned(),
        tags: with_tripwire(tags, options.remove("--tripwire").is_some()),
    }
}

fn decide_command(
    workspace: &str,
    text: &str,
    paths: &[&str],
    options: &mut BTreeMap<String, String>,
) -> Result<Command, langspan::Error> {
    let mut lines = |name: &str| -> Vec<String> {
        options
            .remove(name)
            .map(|joined| joined.split('\n').map(str::to_owned).collect())
            .unwrap_or_default()
    };
    let (keep, avoid) = (lines("--keep"), lines("--avoid"));
    Ok(Command::Decide {
        workspace_id: workspace.into(),
        author: options.remove("--session"),
        text: text.into(),
        paths: paths.iter().map(|path| (*path).into()).collect(),
        keep,
        avoid,
        sender_source: None,
    })
}

fn intent_command(
    session: &str,
    paths: &[&str],
    symbols: &[String],
    options: &mut BTreeMap<String, String>,
) -> Result<Command, langspan::Error> {
    let keys = |value: Option<String>| -> Vec<String> {
        value
            .map(|list| list.split(',').map(str::to_owned).collect())
            .unwrap_or_default()
    };
    let (changes, reads) = (options.remove("--changes"), options.remove("--reads"));
    let (session_id, summary) = (
        session.to_owned(),
        options.remove("--summary").unwrap_or_default(),
    );
    let paths = paths.iter().map(|path| (*path).to_owned()).collect();
    let parts = typed_part(symbols, options)?;
    let ttl_ms = options
        .remove("--ttl-ms")
        .map(|value| value.parse())
        .transpose()
        .map_err(|_| "--ttl-ms must be an unsigned integer")?;
    if changes.is_none() && reads.is_none() && parts.is_empty() {
        return Ok(Command::IntentSet {
            ttl_ms,
            session_id,
            paths,
            summary,
        });
    }
    Ok(Command::IntentPlan {
        ttl_ms,
        session_id,
        paths,
        summary,
        changes: keys(changes),
        reads: keys(reads),
        parts,
    })
}

/// `--kind rename|change_signature|remove|move --symbol NAME [--to NAME]`: the
/// one typed part a command line names (issue #33); the MCP tool takes several.
fn typed_part(
    symbols: &[String],
    options: &mut BTreeMap<String, String>,
) -> Result<Vec<langspan_core::IntentPart>, langspan::Error> {
    let (kind, symbol, to) = (
        options.remove("--kind"),
        symbols.first().cloned(),
        options.remove("--to"),
    );
    let (Some(kind), Some(symbol)) = (kind.as_deref(), symbol) else {
        return if to.is_some() || kind.is_some() {
            Err("--kind and --symbol go together, and --to needs both".into())
        } else {
            Ok(Vec::new())
        };
    };
    let kind = serde_json::from_value(serde_json::Value::String(kind.to_owned()))
        .map_err(|_| "--kind is rename, change_signature, remove or move")?;
    Ok(vec![langspan_core::IntentPart { kind, symbol, to }])
}
