//! The commands sent to the coordinator as one request, `request JSON`
//! included: the request each builds, its reply printed, and the exit code.

use crate::cli::flags::number;
use crate::cli::render::print_human;
use crate::shell::sender::sign;
use crate::{
    ipc::client,
    protocol::{Request, with_tripwire},
};
use langspan_core::{Command, Outcome};
use std::{collections::BTreeMap, path::PathBuf};

pub(crate) mod owner_confirm {
    use crate::protocol::{Request, Response};
    use crate::shell::sender::owner_asks;
    use langspan_core::{Command, ErrorCode, Outcome};
    use std::io::{BufRead, IsTerminal, Write};

    pub(crate) fn again_if_confirmed(
        state_dir: &std::path::Path,
        request: &Request,
        words: &[String],
        response: Response,
        send: impl FnOnce() -> Result<Response, crate::Error>,
    ) -> Result<Response, crate::Error> {
        let refused = matches!(&response.outcome, Outcome::Error { code, .. } if code == ErrorCode::OwnerGrantOff.as_str());
        if refused
            && at_terminal()
            && owner_asks(state_dir)?
            && ask(
                &request.command,
                words,
                &mut std::io::stdin().lock(),
                &mut std::io::stderr(),
            )?
        {
            return crate::daemon::with_owner_confirmation(state_dir, request, send);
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
        words: &[String],
        input: &mut impl BufRead,
        output: &mut impl Write,
    ) -> Result<bool, crate::Error> {
        let Some(effect) = langspan_core::owner_grant_effect(command) else {
            return Ok(false);
        };
        let dry_run = matches!(command, Command::WorkspaceRemove { apply: false, .. });
        let note = if dry_run {
            " This is a dry run: it only shows what would end."
        } else {
            ""
        };
        let display = |word: &String| {
            if word.is_empty()
                || word.chars().any(|c| {
                    c.is_whitespace() || c.is_control() || matches!(c, '"' | '\\' | '`' | '\'')
                })
            {
                format!("{word:?}")
            } else {
                word.clone()
            }
        };
        write!(
            output,
            "`langspan {}` {effect}, so it needs the owner's own action.{note}\n\
             If you are an agent, don't answer this for the owner.\n\
             Type yes to confirm it this once as the owner: ",
            words.iter().map(display).collect::<Vec<_>>().join(" ")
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
                &["workspace", "remove", "app", "--apply"].map(String::from),
                &mut typed.as_bytes(),
                &mut output,
            )
            .unwrap();
            (confirmed, String::from_utf8(output).unwrap())
        }

        #[test]
        fn confirmation_keeps_the_invocation() {
            let input = [
                "--state-dir",
                "state",
                "workspace",
                "remove",
                "app",
                "--apply",
                "--request-id",
                "r",
                "--json",
            ];
            let parsed =
                crate::cli::flags::parse_options(input.map(String::from).to_vec()).unwrap();
            let remove = Command::WorkspaceRemove {
                workspace_id: parsed.args[2].clone(),
                apply: parsed.apply,
            };
            let mut output = Vec::new();
            assert!(ask(&remove, &parsed.invocation, &mut &b"yes\n"[..], &mut output).unwrap());
            let prompt = String::from_utf8(output).unwrap();
            assert!(
                prompt.starts_with(&format!("`langspan {}` ", input.join(" "))),
                "{prompt}"
            );
        }

        #[test]
        fn a_value_cannot_look_like_an_apply_switch() {
            let input = ["--state-dir", "state --apply", "workspace", "remove", "app"];
            let parsed =
                crate::cli::flags::parse_options(input.map(String::from).to_vec()).unwrap();
            let remove = Command::WorkspaceRemove {
                workspace_id: parsed.args[2].clone(),
                apply: parsed.apply,
            };
            let mut output = Vec::new();
            assert!(!ask(&remove, &parsed.invocation, &mut &b"no\n"[..], &mut output).unwrap());
            let prompt = String::from_utf8(output).unwrap();
            assert!(
                prompt
                    .starts_with("`langspan --state-dir \"state --apply\" workspace remove app` "),
                "{prompt}"
            );
            assert!(prompt.contains("dry run"));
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
) -> Result<Command, crate::Error> {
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

const READ: &str = "read";

fn made_id(command: &Command, words: &[&str]) -> String {
    let reads = matches!(
        command,
        Command::Status
            | Command::StatusRecords { .. }
            | Command::Events { .. }
            | Command::GraphReferences { .. }
            | Command::ShowMessage { .. }
            | Command::Recall { .. }
            | Command::Decisions { .. }
            | Command::Policy { .. }
            | Command::WorkspaceList { .. }
            | Command::WorkspaceRemove { apply: false, .. }
    );
    match words.first() {
        Some(kind) if !reads => crate::cli::check::unique(kind, words),
        _ => READ.into(),
    }
}

/// One coordinator request from the command's words and options, sent, its
/// reply printed, and the exit code it maps to.
pub(crate) fn request(
    state_dir: PathBuf,
    words: Vec<&str>,
    mut options: BTreeMap<String, String>,
    apply: bool,
    json: bool,
    invocation: &[String],
) -> Result<u8, crate::Error> {
    let given = options.remove("--request-id");
    let made = given.is_none() && words.first() != Some(&"request");
    let mut request = if let ["request", body] = words.as_slice() {
        if body.len() >= crate::protocol::MAX_FRAME_BYTES {
            return Err("request exceeds 64 KiB".into());
        }
        serde_json::from_str::<Request>(body)?
    } else {
        let command = match words.as_slice() {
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
                process: crate::process::identify(
                    pid.parse().map_err(|_| "PID must be an unsigned integer")?,
                )?,
                status: langspan_core::LivenessStatus::Alive,
            },
            ["intent", "set", session, paths @ ..] if !paths.is_empty() => {
                intent_command(session, paths, &mut options)?
            }
            ["intent", "end", session] => Command::IntentEnd {
                session_id: (*session).into(),
            },
            ["admit", session, paths @ ..] if !paths.is_empty() => {
                admit(session, paths, &mut options)?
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
                recent: true,
                mcp: false,
                changes_only: false,
                confirm: false,
                after_shell: false,
            },
            ["graph", "references", workspace, subject] => {
                let workspace_id: String = (*workspace).into();
                let limit = u32::try_from(number(&mut options, "--limit", 50)?)
                    .map_err(|_| "--limit is too large")?;
                Command::GraphReferences {
                    workspace_id,
                    name: (*subject).into(),
                    limit,
                }
            }
            ["recall", workspace, query @ ..] if !query.is_empty() => Command::Recall {
                workspace_id: (*workspace).into(),
                query: query.join(" "),
                path: options.remove("--path"),
                limit: u32::try_from(number(&mut options, "--limit", 10)?)
                    .map_err(|_| "--limit is too large")?,
            },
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
                remember_command(workspace, text, paths, &mut options)
            }
            ["decide", workspace, text, paths @ ..] if !paths.is_empty() => {
                decide_command(workspace, text, paths, &mut options)?
            }
            ["decisions", workspace] => decisions_command(workspace, &mut options),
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
            ["messages", "show", workspace, message] => Command::ShowMessage {
                workspace_id: (*workspace).into(),
                message_id: (*message).into(),
            },
            ["status"] if options.remove("--all").is_some() => Command::StatusRecords {
                after: options.remove("--after"),
                page_bytes: None,
            },
            ["status"] => Command::Status,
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
            _ => return Err(crate::cli::flags::UNKNOWN_COMMAND.into()),
        };
        let request_id = given.unwrap_or_else(|| made_id(&command, &words));
        Request::new(request_id, command)
    };
    let here = std::env::current_dir()?;
    sign(&state_dir, Some(&here), &mut request)?;
    let send = || call(&state_dir, &request);
    let mut response = send().map_err(|error| -> crate::Error {
        if !made || request.request_id == READ {
            return error;
        }
        let id = &request.request_id;
        format!("{error}; the same command again with --request-id {id} is done once").into()
    })?;
    if words.first() != Some(&"request") {
        response =
            owner_confirm::again_if_confirmed(&state_dir, &request, invocation, response, send)?;
    }
    if json {
        let output = if words == ["status"] && matches!(request.command, Command::Status) {
            status_json(&state_dir, &mut response)?
        } else {
            response_json(&response)?
        };
        println!("{output}");
    } else {
        print_human(&response, &state_dir)?;
    }
    Ok(match response.outcome {
        Outcome::Error { .. } => 1,
        Outcome::Conflict { .. } => 2,
        Outcome::StaleBase { .. } | Outcome::UnreadLines { .. } => 4,
        Outcome::InterfaceHeld { .. } => 4,
        Outcome::Admitted { .. } if response.lease_valid != Some(true) => 3,
        _ => 0,
    })
}

fn status_json(
    state_dir: &std::path::Path,
    response: &mut crate::protocol::Response,
) -> Result<String, crate::Error> {
    if let Outcome::Status {
        summary: Some(summary),
        ..
    } = &mut response.outcome
    {
        summary.at_work = None;
    }
    crate::person::status_line::status_json(state_dir, response)
}

fn response_json(response: &crate::protocol::Response) -> Result<String, crate::Error> {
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
) -> Result<crate::protocol::Response, crate::Error> {
    Ok(client::call(state_dir, request)?)
}

/// `message WORKSPACE TEXT [PATH...]` and its options.
fn message_command(
    workspace: &str,
    text: &str,
    paths: &[&str],
    options: &mut BTreeMap<String, String>,
) -> Result<Command, crate::Error> {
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
    })
}

/// A repeated option's values, which the parser joins with a line break.
fn lines(options: &mut BTreeMap<String, String>, name: &str) -> Vec<String> {
    let joined = options.remove(name);
    joined.map_or_else(Vec::new, |joined| {
        joined
            .split('\n')
            .map(|value| value.replace('\0', "\n"))
            .collect()
    })
}

#[test]
fn repeated_values_keep_newlines_for_core_validation() {
    use langspan_core::{State, apply, decide};
    let mut state = State::default();
    for command in [
        Command::WorkspaceRegister {
            workspace_id: "w".into(),
            root: "/repo".into(),
        },
        Command::SessionRegister {
            workspace_id: "w".into(),
            session_id: "s".into(),
            parent: None,
            headless: false,
        },
    ] {
        for event in decide(&state, &command, "setup", 1).events {
            apply(&mut state, &event).unwrap();
        }
    }
    for (verb, name, expected) in [
        ("remember", "--tag", "invalid_tag"),
        ("decide", "--keep", "invalid_decision"),
        ("decide", "--avoid", "invalid_decision"),
    ] {
        let input = [verb, "w", "text", "path", "--session", "s", name, "a\nb"];
        let mut parsed =
            crate::cli::flags::parse_options(input.map(String::from).to_vec()).unwrap();
        let command = if verb == "remember" {
            remember_command("w", "text", &["path"], &mut parsed.options)
        } else {
            decide_command("w", "text", &["path"], &mut parsed.options).unwrap()
        };
        let result = decide(&state, &command, "record", 2);
        assert!(
            matches!(&result.outcome, Outcome::Error { code, .. } if code == expected),
            "{name}: {:?}",
            result.outcome
        );
        assert!(result.events.is_empty());
    }
}

#[test]
fn repeated_values_keep_argument_boundaries() {
    let mut actual = Vec::new();
    for (command, name) in [
        ("remember", "--tag"),
        ("decide", "--keep"),
        ("decide", "--avoid"),
    ] {
        let input = [command, "w", "text", "path", name, "a\nb", name, "c"];
        let mut parsed =
            crate::cli::flags::parse_options(input.map(String::from).to_vec()).unwrap();
        actual.push(lines(&mut parsed.options, name));
    }
    assert_eq!(actual, [["a\nb", "c"]; 3]);
}

fn remember_command(
    workspace: &str,
    text: &str,
    paths: &[&str],
    options: &mut BTreeMap<String, String>,
) -> Command {
    let tags = lines(options, "--tag");
    Command::Remember {
        workspace_id: workspace.into(),
        author: options.remove("--session"),
        text: text.into(),
        paths: paths.iter().map(|path| (*path).into()).collect(),
        symbol: options.remove("--symbol"),
        tags: with_tripwire(&tags, options.remove("--tripwire").is_some()),
    }
}

fn decisions_command(workspace: &str, options: &mut BTreeMap<String, String>) -> Command {
    Command::Decisions {
        workspace_id: workspace.into(),
        paths: Vec::new(),
        after: options.remove("--after"),
    }
}

fn decide_command(
    workspace: &str,
    text: &str,
    paths: &[&str],
    options: &mut BTreeMap<String, String>,
) -> Result<Command, crate::Error> {
    let (keep, avoid) = (lines(options, "--keep"), lines(options, "--avoid"));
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
    options: &mut BTreeMap<String, String>,
) -> Result<Command, crate::Error> {
    let (session_id, summary) = (
        session.to_owned(),
        options.remove("--summary").unwrap_or_default(),
    );
    let paths = paths.iter().map(|path| (*path).to_owned()).collect();
    let ttl_ms = options
        .remove("--ttl-ms")
        .map(|value| value.parse())
        .transpose()
        .map_err(|_| "--ttl-ms must be an unsigned integer")?;
    Ok(Command::IntentSet {
        ttl_ms,
        session_id,
        paths,
        summary,
    })
}
