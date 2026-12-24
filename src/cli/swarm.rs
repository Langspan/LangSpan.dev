//! The workspace and terminal arguments to the swarm launcher.
use crate::cli::options::no_unused_options;
use crate::cli::swarm_workspace as workspace;
use crate::swarm::{self, launch::Launch};
use std::collections::BTreeMap;
use std::io::IsTerminal;
use std::path::Path;

const OWN_TERMINAL: &str = "Use your own terminal.";
const USAGE: &str = "usage: langspan swarm start --lead HOST [--with HOST,...], swarm check --lead HOST [--with HOST,...] [--wait], swarm start --headless --lead SESSION [--request-id ID], swarm join --session SESSION --request-id ID, swarm add --session SESSION --host claude-code --request-id ID, swarm end --session LEAD [--summary TEXT] --request-id ID, swarm end [SWARM] [--yes], swarm attach [SWARM] [--member NAME], swarm message TEXT [SWARM] [--to NAME], swarm stop [SWARM] [--yes] or swarm view [SWARM] [--follow | --wait | --member NAME]";

pub fn run(
    state: &Path,
    words: &[&str],
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, crate::Error> {
    match words {
        ["add"] => return add(state, options, json),
        ["end"] if options.contains_key("--session") => return end(state, options, json),
        ["end", id @ ..] if id.len() <= 1 => {
            return end_as_owner(state, id.first().copied(), options, json);
        }
        ["join"] => return join(state, options, json),
        ["check"] => return check(state, options, json),
        ["start"] => {
            if options.remove("--headless").is_some() {
                return start_headless(state, options, json);
            }
            let lead = options
                .remove("--lead")
                .ok_or("swarm start requires --lead HOST")?;
            let with = options.remove("--with").map_or_else(Vec::new, |list| {
                list.split(',').map(str::to_owned).collect()
            });
            let goal = options.remove("--goal").unwrap_or_default();
            no_unused_options(options)?;
            let workspace = workspace(state)?;
            let exe = std::env::current_exe()?;
            let mut hosts = vec![(lead, 1)];
            hosts.extend(with.into_iter().map(|host| (host, 1)));
            let terminal = super::ready::on_a_terminal();
            let launch = Launch {
                state_dir: state,
                workspace_id: &workspace.workspace_id,
                root: &workspace.root,
                exe: &exe,
                size: terminal_size(),
                goal: &goal,
                hosts: &hosts,
            };
            let launched = super::ready::start(&launch, terminal && !json, json)?;
            if json {
                println!("{}", serde_json::to_string(&launched)?);
            } else {
                for notice in &launched.notices {
                    eprintln!("{notice}");
                }
                println!(
                    "Started swarm {} with {} agent(s).",
                    launched.swarm_id,
                    launched.members.len()
                );
                if terminal {
                    let id = Some(launched.swarm_id.as_str());
                    show_return(state, &workspace.workspace_id, id, Ok(()))?;
                } else {
                    println!("Go there: langspan swarm attach {}", launched.swarm_id);
                    #[cfg(unix)]
                    if let Some(open) = swarm::requirements::window(
                        &format!(
                            "langspan swarm attach {} --state-dir {}",
                            launched.swarm_id,
                            crate::install::quote(&state.to_string_lossy())
                        ),
                        &workspace.root,
                    ) {
                        println!("Or open it in a new window: {open}");
                    }
                    println!(
                        "None has joined yet. This command ends when one needs you: {}",
                        super::swarm_view::wait::command(state, &launched.swarm_id, &[])?
                    );
                }
            }
        }
        ["attach", id @ ..] if id.len() <= 1 => {
            let member = options.remove("--member");
            no_unused_options(options)?;
            if json {
                return Err("swarm attach uses your terminal; omit --json".into());
            }
            attach(
                state,
                &workspace(state)?.workspace_id,
                id.first().copied(),
                member.as_deref(),
            )?;
        }
        ["message", text, id @ ..] if id.len() <= 1 => {
            return message(state, text, id.first().copied(), options, json);
        }
        ["stop", id @ ..] if id.len() <= 1 => {
            let yes = options.remove("--yes").is_some();
            no_unused_options(options)?;
            if !yes && !json && std::io::stdin().is_terminal() {
                let which = match id.first() {
                    Some(id) => format!("swarm {id}"),
                    None => "the swarm in this workspace".to_owned(),
                };
                let question = format!("Stop {which} and close its agents' panes? [y/N] ");
                if !super::confirmed(&question, false)? {
                    println!("Nothing was stopped.");
                    return Ok(0);
                }
            }
            if let Some(stopped) = try_stop_headless(state, id.first().copied())? {
                if json {
                    println!("{}", serde_json::to_string(&stopped)?);
                } else {
                    println!("Stopped headless swarm {}.", stopped.swarm_id);
                }
                return Ok(0);
            }
            let stopped =
                swarm::stop_selected(state, &workspace(state)?.workspace_id, id.first().copied())?;
            if json {
                println!("{}", serde_json::to_string(&stopped)?);
            } else {
                println!(
                    "Stopped swarm {}. Closed {} pane(s).",
                    stopped.swarm_id,
                    stopped.killed.len()
                );
                if !stopped.left.is_empty() {
                    println!("Panes left open: {}", stopped.left.join(", "));
                }
            }
        }
        ["view", id @ ..] if id.len() <= 1 => {
            return view(state, id.first().copied(), options, json);
        }
        _ => return Err(USAGE.into()),
    }
    Ok(0)
}

fn view(
    state: &Path,
    id: Option<&str>,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, crate::Error> {
    use super::swarm_view;
    let follow = options.remove("--follow").is_some();
    let wait = options.remove("--wait").is_some();
    let member = options.remove("--member");
    let seen = options.remove("--seen").unwrap_or_default();
    no_unused_options(options)?;
    if json {
        return Err("swarm view prints text; omit --json".into());
    }
    match (follow, wait, member) {
        (false, false, Some(member)) => swarm_view::show_member(state, id, &member),
        (false, true, None) => swarm_view::wait(state, id, &seen),
        (follow, false, None) => swarm_view::run(state, id, follow),
        _ => Err("Use one of --follow, --wait and --member".into()),
    }
}

#[cfg(unix)]
fn check(
    state: &Path,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, crate::Error> {
    use serde_json::Value;
    use std::time::{Duration, Instant};
    let wait = options.remove("--wait").is_some();
    let mut hosts = vec![
        options
            .remove("--lead")
            .ok_or("swarm check requires --lead HOST")?,
    ];
    let with = options.remove("--with").unwrap_or_default();
    hosts.extend((with.split(',').filter(|host| !host.is_empty())).map(str::to_owned));
    no_unused_options(options)?;
    let cwd = std::env::current_dir()?;
    let until = Instant::now() + Duration::from_secs(9 * 60);
    let mut signed_in = Vec::new();
    let found = loop {
        let asked = (hosts.as_slice(), signed_in.as_slice());
        let found = swarm::launch::check(state, &cwd, asked, &super::ready::agreement)?;
        let person = |need: &Value| need.get("after_yes") == Some(&Value::Bool(false));
        let missing = found.get("missing").and_then(Value::as_array);
        let waits = missing.is_some_and(|missing| missing.iter().any(person));
        if !(wait && waits) || Instant::now() > until {
            break found;
        }
        let signs_in = |host: &String| {
            let own = |need: &Value| {
                need.get("tool").and_then(Value::as_str) == Some(host)
                    && need.get("sign_in") == Some(&Value::Bool(true))
            };
            missing.is_some_and(|missing| missing.iter().any(own))
        };
        signed_in = (hosts.iter().filter(|host| !signs_in(host)))
            .cloned()
            .collect();
        let pause = if signed_in.len() < hosts.len() { 5 } else { 2 };
        crate::process::bounded::wait_for_deadline(Instant::now() + Duration::from_secs(pause));
    };
    if json {
        println!("{found}");
    } else {
        println!("{found:#}");
    }
    Ok(u8::from(found.get("ready") != Some(&Value::Bool(true))))
}

#[cfg(not(unix))]
fn check(
    state: &Path,
    _options: &mut BTreeMap<String, String>,
    _json: bool,
) -> Result<u8, crate::Error> {
    workspace(state).map(|_| 0)
}

fn unique_id(kind: &str, fields: &[&str]) -> String {
    static NONCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nonce = format!(
        "{}-{}-{}",
        crate::time::clock::now_ms(),
        std::process::id(),
        NONCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let mut all = fields.to_vec();
    all.push(&nonce);
    crate::ids::wire_id(kind, &all)
}

fn start_headless(
    state: &Path,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, crate::Error> {
    if options.contains_key("--with") {
        return Err(
            "swarm start --headless does not take --with; workers join with swarm join --session SESSION --request-id ID"
                .into(),
        );
    }
    let lead = options
        .remove("--lead")
        .ok_or("swarm start --headless requires --lead SESSION")?;
    let request_id = options.remove("--request-id");
    no_unused_options(options)?;
    let response = start_headless_request(&lead, request_id, |request| {
        crate::ipc::client::call(state, request)
    })?;
    if json {
        println!("{}", serde_json::to_string(&response)?);
    } else if let langspan_core::Outcome::Error { code, message } = &response.outcome {
        return Err(format!("{code}: {message}").into());
    } else if let langspan_core::Outcome::Swarm { swarm } = &response.outcome {
        println!(
            "Started headless swarm {} in workspace {} with lead {}.",
            swarm.swarm_id, swarm.workspace_id, lead
        );
    } else {
        crate::cli::render::print_human(&response, state)?;
    }
    Ok(u8::from(matches!(
        response.outcome,
        langspan_core::Outcome::Error { .. }
    )))
}

fn start_headless_request(
    lead: &str,
    request_id: Option<String>,
    mut ask: impl FnMut(
        &crate::protocol::Request,
    ) -> Result<crate::protocol::Response, crate::ipc::client::ClientError>,
) -> Result<crate::protocol::Response, crate::Error> {
    let (id, swarm_id) = match request_id {
        Some(id) => {
            let swarm_id = crate::ids::wire_id("swarm", &[lead, &id]);
            (id, swarm_id)
        }
        None => {
            if let Some(observed) = live_headless_lead_response(&mut ask, lead)? {
                return Ok(observed);
            }
            let swarm_id = unique_id("swarm", &[lead]);
            let id = unique_id("swarm-headless-start", &[lead, &swarm_id]);
            (id, swarm_id)
        }
    };
    let request = crate::protocol::Request::new(
        id,
        langspan_core::Command::SwarmHeadless {
            session_id: lead.into(),
            start: Some(swarm_id),
        },
    );
    Ok(ask(&request)?)
}

fn join(
    state: &Path,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, crate::Error> {
    let session = options
        .remove("--session")
        .ok_or("swarm join requires --session SESSION")?;
    let id = options
        .remove("--request-id")
        .ok_or("swarm join requires --request-id ID")?;
    no_unused_options(options)?;
    let request = crate::protocol::Request::new(
        id,
        langspan_core::Command::SwarmHeadless {
            session_id: session.clone().into(),
            start: None,
        },
    );
    let response = crate::ipc::client::call(state, &request)?;
    if json {
        println!("{}", serde_json::to_string(&response)?);
    } else if let langspan_core::Outcome::Error { code, message } = &response.outcome {
        return Err(format!("{code}: {message}").into());
    } else if let langspan_core::Outcome::Swarm { swarm } = &response.outcome {
        println!(
            "Joined headless swarm {} as {} ({} member(s)).",
            swarm.swarm_id,
            session,
            swarm.members.len()
        );
    } else {
        crate::cli::render::print_human(&response, state)?;
    }
    Ok(u8::from(matches!(
        response.outcome,
        langspan_core::Outcome::Error { .. }
    )))
}

fn session_workspace_with(
    ask: &mut impl FnMut(
        &crate::protocol::Request,
    ) -> Result<crate::protocol::Response, crate::ipc::client::ClientError>,
    session_id: &str,
) -> Result<Option<String>, crate::Error> {
    let mut read = |command| {
        ask(&crate::protocol::Request::new("read", command)).map(|response| response.outcome)
    };
    let (view, summary) = crate::ipc::client::status_with(&mut read, &[])?;
    let state = if summary.omitted_sessions > 0 {
        crate::ipc::client::read_all(&mut read)?
    } else {
        view
    };
    Ok(state
        .sessions()
        .get(session_id)
        .map(|session| session.workspace_id.clone()))
}

fn swarm_get_with(
    ask: &mut impl FnMut(
        &crate::protocol::Request,
    ) -> Result<crate::protocol::Response, crate::ipc::client::ClientError>,
    workspace_id: &str,
    swarm_id: Option<&str>,
) -> Result<Option<crate::protocol::Response>, crate::Error> {
    let request = crate::protocol::Request::new(
        crate::ids::wire_id("swarm-read", &[workspace_id, swarm_id.unwrap_or("")]),
        langspan_core::Command::SwarmGet {
            swarm_id: swarm_id.map(str::to_owned),
            workspace_id: workspace_id.into(),
        },
    );
    let response = ask(&request)?;
    match &response.outcome {
        langspan_core::Outcome::Swarm { .. } => Ok(Some(response)),
        langspan_core::Outcome::Error { code, .. }
            if code == langspan_core::ErrorCode::InvalidSwarm.as_str()
                || code == langspan_core::ErrorCode::WorkspaceNotFound.as_str() =>
        {
            Ok(None)
        }
        langspan_core::Outcome::Error { message, .. } => Err(message.clone().into()),
        other => Err(format!("unexpected reply: {other:?}").into()),
    }
}

fn is_live_headless_lead(swarm: &langspan_core::Swarm, lead: &str) -> bool {
    swarm.headless
        && !swarm.stopped
        && swarm.ended.is_none()
        && swarm.members.iter().any(|member| {
            member.reservation.lead
                && member.reservation.session_id == lead
                && member.state == langspan_core::SwarmMemberState::Joined
        })
}

pub fn wait_for_assignment(state: &Path, session: &str, json: bool) -> Result<u8, crate::Error> {
    use langspan_core::{Command, Outcome, Recipient, SwarmMemberState};
    use std::time::{Duration, Instant};
    let id = std::env::var("LANGSPAN_SWARM").map_err(|_| "--wait needs a swarm worker pane")?;
    let mut ask = |request: &crate::protocol::Request| crate::ipc::client::call(state, request);
    let workspace_id =
        session_workspace_with(&mut ask, session)?.ok_or("Unknown worker session.")?;
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let response =
            swarm_get_with(&mut ask, &workspace_id, Some(&id))?.ok_or("The swarm has ended.")?;
        let Outcome::Swarm { swarm } = response.outcome else {
            return Err("Expected the swarm roster.".into());
        };
        if swarm.stopped
            || swarm.ended.is_some()
            || !swarm.members.iter().any(|m| {
                m.reservation.session_id == session
                    && !m.reservation.lead
                    && matches!(
                        m.state,
                        SwarmMemberState::Requested
                            | SwarmMemberState::Reserved
                            | SwarmMemberState::Started
                            | SwarmMemberState::Joined
                    )
            })
        {
            return Err("The session is no longer a joined worker of this swarm.".into());
        }
        let lead = swarm
            .members
            .iter()
            .find(|m| m.reservation.lead)
            .ok_or("Missing swarm lead.")?;
        let (view, _) = crate::ipc::client::status_from(state, &["messages"])?;
        if let Some(message) = view
            .messages()
            .get(&workspace_id)
            .into_iter()
            .flatten()
            .find(|m| {
                m.from.as_deref() == Some(lead.reservation.session_id.as_str())
                    && !m.retracted
                    && matches!(&m.to, Recipient::Session { session_id } if session_id == session)
            })
        {
            let reply = ask(&crate::protocol::Request::new(
                "read",
                Command::ShowMessage {
                    workspace_id: workspace_id.clone(),
                    message_id: message.message_id.clone(),
                },
            ))?;
            if let Outcome::MessageShown { message } = &reply.outcome
                && !message.retracted
            {
                if json {
                    println!("{}", serde_json::to_string(&reply)?);
                } else {
                    crate::cli::render::print_human(&reply, state)?;
                }
                std::io::Write::flush(&mut std::io::stdout())?;
                let acked = ask(&crate::protocol::Request::new(
                    format!(
                        "wait-ack-{}",
                        crate::ids::sha256::hex(
                            &crate::ids::sha256::digest(message.message_id.as_bytes())[..16]
                        )
                    ),
                    Command::AckMessage {
                        session_id: session.to_owned(),
                        message_id: message.message_id.clone(),
                        pushed: false,
                    },
                ))?;
                if let Outcome::Error { message, .. } = acked.outcome {
                    return Err(message.into());
                }
                return Ok(0);
            }
        }
        if Instant::now() >= deadline {
            return Err("Still waiting for the lead. Run the wait again.".into());
        }
        crate::process::bounded::wait_for_deadline(
            (Instant::now() + Duration::from_secs(1)).min(deadline),
        );
    }
}

fn live_headless_lead_response(
    ask: &mut impl FnMut(
        &crate::protocol::Request,
    ) -> Result<crate::protocol::Response, crate::ipc::client::ClientError>,
    lead: &str,
) -> Result<Option<crate::protocol::Response>, crate::Error> {
    let Some(workspace_id) = session_workspace_with(ask, lead)? else {
        return Ok(None);
    };
    let Some(response) = swarm_get_with(ask, &workspace_id, None)? else {
        return Ok(None);
    };
    match &response.outcome {
        langspan_core::Outcome::Swarm { swarm } if is_live_headless_lead(swarm, lead) => {
            Ok(Some(response))
        }
        _ => Ok(None),
    }
}

fn find_headless_swarm_by_id(state: &Path, target: &str) -> Result<Option<String>, crate::Error> {
    let (snapshot, _) = crate::ipc::client::status_from(state, &["workspaces"])?;
    let mut ask = |request: &crate::protocol::Request| crate::ipc::client::call(state, request);
    for workspace_id in snapshot.workspaces().keys() {
        let Some(response) = swarm_get_with(&mut ask, workspace_id.as_str(), Some(target))? else {
            continue;
        };
        if let langspan_core::Outcome::Swarm { swarm } = response.outcome
            && swarm.headless
        {
            return Ok(Some(swarm.swarm_id));
        }
    }
    Ok(None)
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct EndTarget {
    swarm_id: String,
}

fn end_target_dir(state: &Path) -> std::path::PathBuf {
    state.join("swarm").join("end-targets")
}

fn end_target_path(state: &Path, request_id: &str) -> std::path::PathBuf {
    end_target_dir(state).join(crate::ids::wire_id("swarm-end-target", &[request_id]))
}

fn read_end_target(state: &Path, request_id: &str) -> Result<Option<String>, crate::Error> {
    let path = end_target_path(state, request_id);
    let Some(bytes) = crate::fs::local::read_private(&path, 512)? else {
        return Ok(None);
    };
    let target: EndTarget = serde_json::from_slice(&bytes).map_err(|error| {
        crate::text::newer_record(&path, &error)
            .map_or_else(|| crate::Error::from(error), crate::Error::from)
    })?;
    Ok(Some(target.swarm_id))
}

fn record_end_target(
    state: &Path,
    request_id: &str,
    swarm_id: &str,
) -> Result<String, crate::Error> {
    let dir = end_target_dir(state);
    crate::fs::local::private_directory(&dir)?;
    let path = end_target_path(state, request_id);
    let bytes = serde_json::to_vec(&EndTarget {
        swarm_id: swarm_id.to_owned(),
    })?;
    if crate::fs::local::prepare_file(&path, &bytes)?.publish_once()? {
        return Ok(swarm_id.to_owned());
    }
    read_end_target(state, request_id)?
        .ok_or_else(|| "Could not read recorded swarm end target.".into())
}

fn live_headless_swarm_for_session(state: &Path, session: &str) -> Result<String, crate::Error> {
    let missing =
        || "Run swarm end from the joined lead's pane, or pass a headless swarm lead's --session.";
    let mut ask = |request: &crate::protocol::Request| crate::ipc::client::call(state, request);
    let workspace_id = session_workspace_with(&mut ask, session)?.ok_or_else(missing)?;
    let Some(response) = swarm_get_with(&mut ask, &workspace_id, None)? else {
        return Err(missing().into());
    };
    match response.outcome {
        langspan_core::Outcome::Swarm { swarm }
            if swarm.headless
                && swarm
                    .members
                    .iter()
                    .any(|member| member.reservation.session_id == session) =>
        {
            Ok(swarm.swarm_id)
        }
        _ => Err(missing().into()),
    }
}

fn headless_end_target(
    state: &Path,
    request_id: &str,
    session: &str,
) -> Result<String, crate::Error> {
    if !request_id.is_empty()
        && let Some(swarm_id) = read_end_target(state, request_id)?
    {
        return Ok(swarm_id);
    }
    let swarm_id = live_headless_swarm_for_session(state, session)?;
    if request_id.is_empty() {
        return Ok(swarm_id);
    }
    record_end_target(state, request_id, &swarm_id)
}

pub fn check_owner(
    state: &Path,
    (action, target): (&str, &str),
    instead: &str,
) -> Result<(), crate::Error> {
    if std::env::var_os("LANGSPAN_SWARM_MEMBER").is_some() {
        return Err(format!("Only the owner can {action} {target}. {instead}").into());
    }
    #[cfg(unix)]
    {
        let caller = crate::process::ancestors(64, crate::process::STOP_LISTING_TIMEOUT)
            .ok_or_else(|| {
                format!("Cannot verify whether the owner asks to {action} {target}. {instead}")
            })?;
        let bindings = crate::ipc::client::full_state(state)?;
        if let Some(binding) = bindings
            .session_liveness()
            .values()
            .find(|b| caller.contains(&b.process))
        {
            let session = &binding.session_id;
            return Err(format!(
                "Only the owner can {action} {target}. Session {session} cannot {action} it. {instead}"
            )
            .into());
        }
    }
    #[cfg(not(unix))]
    let _ = state;
    Ok(())
}

fn try_stop_headless(
    state: &Path,
    id: Option<&str>,
) -> Result<Option<swarm::Stopped>, crate::Error> {
    let swarm_id = match workspace(state) {
        Ok(ws) => {
            let request = crate::protocol::Request::new(
                crate::ids::wire_id("swarm-read", &[&ws.workspace_id, id.unwrap_or("")]),
                langspan_core::Command::SwarmGet {
                    swarm_id: id.map(str::to_owned),
                    workspace_id: ws.workspace_id.into(),
                },
            );
            match crate::ipc::client::call(state, &request) {
                Ok(response) => match response.outcome {
                    langspan_core::Outcome::Swarm { swarm } if swarm.headless => {
                        Some(swarm.swarm_id)
                    }
                    _ => None,
                },
                Err(_) => None,
            }
        }
        Err(_) => match id {
            Some(target) => find_headless_swarm_by_id(state, target).ok().flatten(),
            None => None,
        },
    };
    let Some(swarm_id) = swarm_id else {
        return Ok(None);
    };
    check_owner(state, ("stop", "a swarm"), OWN_TERMINAL)?;
    let request = crate::protocol::Request::new(
        crate::ids::wire_id("swarm-stop", &[&swarm_id]),
        langspan_core::Command::SwarmStop {
            swarm_id: swarm_id.clone(),
        },
    );
    let response = crate::ipc::client::call(state, &request)?;
    if let langspan_core::Outcome::Error { message, .. } = response.outcome {
        return Err(message.into());
    }
    Ok(Some(swarm::Stopped {
        swarm_id,
        killed: Vec::new(),
        left: Vec::new(),
    }))
}

fn end(
    state: &Path,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, crate::Error> {
    let by = options
        .remove("--session")
        .ok_or("swarm end requires --session LEAD")?;
    let id = options
        .remove("--request-id")
        .ok_or("swarm end requires --request-id ID")?;
    let summary = options.remove("--summary");
    no_unused_options(options)?;
    let swarm_id = match std::env::var("LANGSPAN_SWARM") {
        Ok(id) => id,
        Err(_) => headless_end_target(state, &id, &by)?,
    };
    let request = crate::protocol::Request::new(
        id,
        langspan_core::Command::SwarmEnd {
            swarm_id: swarm_id.clone(),
            by: Some(by.into()),
            confirmed: false,
            summary,
        },
    );
    let response = crate::ipc::client::call(state, &request)?;
    if json {
        println!("{}", serde_json::to_string(&response)?);
    } else if let langspan_core::Outcome::Error { code, message } = &response.outcome {
        return Err(format!("{code}: {message}").into());
    } else if let langspan_core::Outcome::Swarm { swarm } = &response.outcome
        && swarm.headless
    {
        println!("Ended headless swarm {swarm_id}.");
    } else {
        println!("Ended swarm {swarm_id}. Its panes are open for review.");
    }
    Ok(u8::from(matches!(
        response.outcome,
        langspan_core::Outcome::Error { .. }
    )))
}

fn add(
    state: &Path,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, crate::Error> {
    let by = options
        .remove("--session")
        .ok_or("swarm add requires --session SESSION")?;
    let host = options
        .remove("--host")
        .ok_or("swarm add requires --host claude-code")?;
    let id = options
        .remove("--request-id")
        .ok_or("swarm add requires --request-id ID")?;
    no_unused_options(options)?;
    let swarm_id = std::env::var("LANGSPAN_SWARM")
        .map_err(|_| "Run swarm add from the joined lead's pane.")?;
    let session_id = swarm::prepare_added_session(
        state,
        &workspace(state)?.workspace_id,
        &swarm_id,
        &host,
        &id,
    )?;
    let request = crate::protocol::Request::new(
        id,
        langspan_core::Command::SwarmAdd {
            swarm_id,
            by: by.into(),
            host,
            session_id: session_id.clone(),
        },
    );
    let response = crate::ipc::client::call(state, &request)?;
    if json {
        println!("{}", serde_json::to_string(&response)?);
    } else if let langspan_core::Outcome::Error { code, message } = &response.outcome {
        return Err(format!("{code}: {message}").into());
    } else if let langspan_core::Outcome::Swarm { swarm } = &response.outcome {
        let member = swarm
            .members
            .iter()
            .find(|m| m.reservation.session_id == session_id)
            .ok_or("The coordinator did not return the requested member.")?;
        println!(
            "Requested {} in swarm {}.",
            member.reservation.name, swarm.swarm_id
        );
    } else {
        crate::cli::render::print_human(&response, state)?;
    }
    Ok(u8::from(matches!(
        response.outcome,
        langspan_core::Outcome::Error { .. }
    )))
}

fn end_as_owner(
    state: &Path,
    id: Option<&str>,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, crate::Error> {
    let yes = options.remove("--yes").is_some();
    no_unused_options(options)?;
    check_owner(state, ("end", "a swarm"), OWN_TERMINAL)?;
    let mut ask = |request: &crate::protocol::Request| crate::ipc::client::call(state, request);
    let found = swarm_get_with(&mut ask, &workspace(state)?.workspace_id, id)?;
    let Some(langspan_core::Outcome::Swarm { swarm }) = found.map(|found| found.outcome) else {
        return Err("No such swarm is running in this workspace.".into());
    };
    let swarm_id = swarm.swarm_id;
    if !yes {
        if !std::io::stdin().is_terminal() {
            return Err(format!(
                "Not run from a terminal and no --yes, so swarm {swarm_id} still runs. Run `langspan swarm end {swarm_id} --yes` to end it."
            )
            .into());
        }
        let question = format!("End swarm {swarm_id}? Its panes stay open for review. [y/N] ");
        if !super::confirmed(&question, false)? {
            println!("Swarm {swarm_id} still runs.");
            return Ok(0);
        }
    }
    let request = crate::protocol::Request::new(
        crate::ids::wire_id("swarm-owner-end", &[&swarm_id]),
        langspan_core::Command::SwarmEnd {
            swarm_id: swarm_id.clone(),
            by: None,
            confirmed: true,
            summary: None,
        },
    );
    let response = ask(&request)?;
    if json {
        println!("{}", serde_json::to_string(&response)?);
    } else if let langspan_core::Outcome::Error { code, message } = &response.outcome {
        return Err(format!("{code}: {message}").into());
    } else {
        println!("Ended swarm {swarm_id}. Its panes are open for review.");
    }
    Ok(u8::from(matches!(
        response.outcome,
        langspan_core::Outcome::Error { .. }
    )))
}

fn terminal_size() -> (u16, u16) {
    #[cfg(unix)]
    {
        use rustix::termios::tcgetwinsize;
        let sizes = [
            tcgetwinsize(std::io::stdout()),
            tcgetwinsize(std::io::stdin()),
            tcgetwinsize(std::io::stderr()),
        ];
        let size = (sizes.into_iter().flatten()).find(|size| size.ws_col > 0 && size.ws_row > 0);
        if let Some(size) = size {
            return (size.ws_col, size.ws_row);
        }
    }
    (80, 24)
}

fn message(
    state: &Path,
    text: &str,
    id: Option<&str>,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, crate::Error> {
    use super::swarm_view;
    let to = options.remove("--to");
    no_unused_options(options)?;
    let workspace_id = workspace(state)?.workspace_id;
    let dashboard = swarm_view::dashboard(state)?;
    let view = swarm_view::swarm(&dashboard, &workspace_id, id)?;
    let to: Vec<(String, String)> = match to {
        Some(name) => {
            let who = swarm_view::named(&dashboard, view, &name)?;
            vec![(who.session_id, who.name)]
        }
        None => (view.swarm.members.iter())
            .filter(|m| m.state == langspan_core::SwarmMemberState::Joined)
            .map(|m| (m.reservation.session_id.clone(), m.reservation.name.clone()))
            .collect(),
    };
    if to.is_empty() {
        return Err("No member has joined yet to read it.".into());
    }
    let (from, source) = crate::shell::sender::resolve(state, &std::env::current_dir()?, None)?;
    if from.is_none() {
        let instead = "Run `langspan swarm message` directly in the session's own shell, so it is named as the sender.";
        check_owner(state, ("write as the owner to", "a swarm"), instead)?;
    }
    let mut sent = Vec::new();
    for (session, name) in to
        .iter()
        .filter(|(session, _)| from.as_ref() != Some(session))
    {
        let request = crate::protocol::Request::new(
            unique_id("swarm-message", &[&workspace_id, session, text]),
            langspan_core::Command::SendMessage {
                workspace_id: workspace_id.clone(),
                from: from.clone(),
                to: Some(session.clone()),
                text: text.to_owned(),
                paths: Vec::new(),
                to_paths: Vec::new(),
                to_symbol: None,
                remote: false,
                sender_source: source.map(str::to_owned),
                now: false,
            },
        );
        let outcome = crate::ipc::client::call(state, &request)?.outcome;
        if let langspan_core::Outcome::Error { message, .. } = outcome {
            let before = if sent.is_empty() {
                String::new()
            } else {
                format!(" It did reach {}.", sent.join(", "))
            };
            return Err(format!("Not sent to {name}: {message}{before}").into());
        }
        sent.push(name.as_str());
    }
    if json {
        println!("{}", serde_json::json!({"sent_to": sent}));
    } else {
        println!(
            "Sent to {}. Each reads it at its next step.",
            sent.join(", ")
        );
    }
    Ok(0)
}

fn attach(
    state: &Path,
    workspace: &str,
    id: Option<&str>,
    member: Option<&str>,
) -> Result<(), crate::Error> {
    let owner = check_owner(state, ("attach to", "a swarm"), OWN_TERMINAL);
    if let Some(member) = member {
        owner?;
        let dashboard = super::swarm_view::dashboard(state)?;
        let view = super::swarm_view::swarm(&dashboard, workspace, id)?;
        let who = super::swarm_view::named(&dashboard, view, member)?;
        let pane = (who.pane_id).ok_or_else(|| format!("{} has no pane to go to.", who.name))?;
        let id = view.swarm.swarm_id.as_str();
        if !swarm::control(state, id)?.focus(&pane)? {
            return Err(format!("{}'s pane no longer belongs to this swarm.", who.name).into());
        }
        return show_return(state, workspace, Some(id), Ok(()));
    }
    let id = match id {
        Some(id) => Some(id.to_owned()),
        None => swarm::review_runs(state, workspace)?.into_iter().next(),
    };
    if owner.is_ok()
        && let Some(id) = &id
        && let Ok(dashboard) = super::swarm_view::dashboard(state)
        && let Some(view) = dashboard.swarms.iter().find(|v| &v.swarm.swarm_id == id)
        && let Some(pane) = super::swarm_view::waiting(view).and_then(|m| m.pane.as_ref())
        && let Err(error) = swarm::control(state, id).and_then(|c| c.focus(&pane.pane_id))
    {
        eprintln!("Could not go to the waiting agent: {error}");
    }
    show_return(state, workspace, id.as_deref(), owner)
}

fn show_return(
    state: &Path,
    workspace: &str,
    id: Option<&str>,
    owner: Result<(), crate::Error>,
) -> Result<(), crate::Error> {
    if let Some(destination) = swarm::return_to_swarm(state, workspace, id, owner)? {
        println!("{destination}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use langspan_core::{Command, Event, Outcome, State, apply, decide};
    use std::cell::RefCell;

    fn run_command(state: &mut State, request_id: &str, command: &Command) -> Outcome {
        let decision = decide(state, command, request_id, 10);
        for event in &decision.events {
            apply(state, event).unwrap();
        }
        decision.outcome
    }

    fn seed_handover_state() -> State {
        let mut state = State::default();
        apply(&mut state, &Event::Booted { generation: 1 }).unwrap();
        let outcome = run_command(
            &mut state,
            "ws-1",
            &Command::WorkspaceRegister {
                workspace_id: "w".into(),
                root: "/tmp/w".into(),
            },
        );
        assert!(matches!(outcome, Outcome::Workspace { .. }), "{outcome:?}");
        for (rid, session_id) in [("reg-a", "codex.lead_a"), ("reg-b", "codex.lead_b")] {
            let outcome = run_command(
                &mut state,
                rid,
                &Command::SessionRegister {
                    session_id: session_id.into(),
                    workspace_id: "w".into(),
                    parent: None,
                    headless: true,
                },
            );
            assert!(matches!(outcome, Outcome::Session { .. }), "{outcome:?}");
        }
        let started = run_command(
            &mut state,
            "start-a",
            &Command::SwarmHeadless {
                session_id: "codex.lead_a".into(),
                start: Some("swarm-a".into()),
            },
        );
        assert!(matches!(started, Outcome::Swarm { .. }), "{started:?}");
        state
    }

    fn response_for(
        state: &RefCell<State>,
        sent: &RefCell<Vec<Command>>,
        request: &crate::protocol::Request,
    ) -> Result<crate::protocol::Response, crate::ipc::client::ClientError> {
        sent.borrow_mut().push(request.command.clone());
        let mut state = state.borrow_mut();
        let outcome = run_command(&mut state, &request.request_id, &request.command);
        Ok(crate::protocol::Response {
            version: crate::protocol::PROTOCOL_VERSION,
            request_id: request.request_id.clone(),
            replayed: false,
            generation: state.generation(),
            lease_valid: None,
            outcome,
        })
    }

    #[test]
    fn implicit_start_retry_does_not_join_new_swarm_after_handover() {
        let state = RefCell::new(seed_handover_state());
        let sent = RefCell::new(Vec::new());
        let reply = start_headless_request("codex.lead_a", None, |request| {
            let response = response_for(&state, &sent, request)?;
            if matches!(request.command, Command::SwarmGet { .. }) {
                let mut current = state.borrow_mut();
                let ended = run_command(
                    &mut current,
                    "end-a",
                    &Command::SwarmEnd {
                        swarm_id: "swarm-a".into(),
                        by: Some("codex.lead_a".into()),
                        confirmed: false,
                        summary: None,
                    },
                );
                assert!(matches!(ended, Outcome::Swarm { .. }), "{ended:?}");
                let started_b = run_command(
                    &mut current,
                    "start-b",
                    &Command::SwarmHeadless {
                        session_id: "codex.lead_b".into(),
                        start: Some("swarm-b".into()),
                    },
                );
                assert!(matches!(started_b, Outcome::Swarm { .. }), "{started_b:?}");
            }
            Ok(response)
        })
        .unwrap();
        let Outcome::Swarm { swarm } = reply.outcome else {
            panic!("expected observed swarm A: {reply:?}");
        };
        assert_eq!(swarm.swarm_id, "swarm-a");
        assert!(
            !sent
                .borrow()
                .iter()
                .any(|command| matches!(command, Command::SwarmHeadless { .. })),
            "implicit retry must not issue a join: {:?}",
            sent.borrow()
        );
        let live = run_command(
            &mut state.borrow_mut(),
            "get-b",
            &Command::SwarmGet {
                swarm_id: None,
                workspace_id: "w".into(),
            },
        );
        let Outcome::Swarm { swarm: live } = live else {
            panic!("expected live swarm B: {live:?}");
        };
        assert_eq!(live.swarm_id, "swarm-b");
        assert_eq!(live.members.len(), 1);
        assert_eq!(live.members[0].reservation.session_id, "codex.lead_b");
    }

    #[test]
    fn implicit_start_after_handover_refuses_workspace_busy() {
        let state = RefCell::new(seed_handover_state());
        {
            let mut current = state.borrow_mut();
            run_command(
                &mut current,
                "end-a",
                &Command::SwarmEnd {
                    swarm_id: "swarm-a".into(),
                    by: Some("codex.lead_a".into()),
                    confirmed: false,
                    summary: None,
                },
            );
            run_command(
                &mut current,
                "start-b",
                &Command::SwarmHeadless {
                    session_id: "codex.lead_b".into(),
                    start: Some("swarm-b".into()),
                },
            );
        }
        let sent = RefCell::new(Vec::new());
        let reply = start_headless_request("codex.lead_a", None, |request| {
            response_for(&state, &sent, request)
        })
        .unwrap();
        assert!(
            matches!(&reply.outcome, Outcome::Error { code, .. } if code == "workspace_busy"),
            "{reply:?}"
        );
        let live = run_command(
            &mut state.borrow_mut(),
            "get-b",
            &Command::SwarmGet {
                swarm_id: None,
                workspace_id: "w".into(),
            },
        );
        let Outcome::Swarm { swarm: live } = live else {
            panic!("expected live swarm B: {live:?}");
        };
        assert_eq!(live.members.len(), 1);
        assert_eq!(live.members[0].reservation.session_id, "codex.lead_b");
    }

    #[test]
    fn end_target_is_preserved_once_and_refuses_newer_record() {
        let dir = std::env::temp_dir().join(format!("ls-end-target-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(read_end_target(&dir, "end-1").unwrap(), None);
        assert_eq!(
            record_end_target(&dir, "end-1", "swarm-a").unwrap(),
            "swarm-a"
        );
        assert_eq!(
            record_end_target(&dir, "end-1", "swarm-b").unwrap(),
            "swarm-a"
        );
        assert_eq!(
            read_end_target(&dir, "end-1").unwrap().as_deref(),
            Some("swarm-a")
        );
        let future = end_target_path(&dir, "end-future");
        crate::fs::local::replace_private(
            &end_target_dir(&dir),
            future.file_name().unwrap().to_str().unwrap(),
            br#"{"swarm_id":"swarm-a","from_the_future":1}"#,
        )
        .unwrap();
        let error = read_end_target(&dir, "end-future").unwrap_err().to_string();
        assert!(error.contains("from_the_future"), "{error}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
