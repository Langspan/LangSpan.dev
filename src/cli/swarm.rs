//! The workspace and terminal arguments to the swarm launcher.
use crate::cli::options::no_unused_options;
use crate::cli::swarm_workspace as workspace;
use crate::swarm::{self, launch::Launch};
use std::collections::BTreeMap;
use std::path::Path;

const USAGE: &str = "usage: langspan swarm start --lead HOST [--with HOST,...], swarm start --headless --lead SESSION [--request-id ID], swarm join --session SESSION --request-id ID, swarm add --session SESSION --host claude-code --request-id ID, swarm end --session LEAD [--summary TEXT] --request-id ID, swarm attach [SWARM], swarm stop [SWARM] or swarm view [SWARM]";

pub fn run(
    state: &Path,
    words: &[&str],
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, crate::Error> {
    match words {
        ["add"] => return add(state, options, json),
        ["end"] => return end(state, options, json),
        ["join"] => return join(state, options, json),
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
            no_unused_options(options)?;
            let workspace = workspace(state)?;
            let exe = std::env::current_exe()?;
            let mut hosts = vec![(lead, 1)];
            hosts.extend(with.into_iter().map(|host| (host, 1)));
            let launched = crate::swarm::launch::start(&Launch {
                state_dir: state,
                workspace_id: &workspace.workspace_id,
                root: &workspace.root,
                exe: &exe,
                size: crossterm::terminal::size().unwrap_or((80, 24)),
                goal: "",
                hosts: &hosts,
            })
            .map_err(|failure| failure.error)?;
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
                show_return(state, &workspace.workspace_id, Some(&launched.swarm_id))?;
            }
        }
        ["attach", id @ ..] if id.len() <= 1 => {
            no_unused_options(options)?;
            if json {
                return Err("swarm attach uses your terminal; omit --json".into());
            }
            show_return(state, &workspace(state)?.workspace_id, id.first().copied())?;
        }
        ["stop", id @ ..] if id.len() <= 1 => {
            no_unused_options(options)?;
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
            no_unused_options(options)?;
            if json {
                return Err("swarm view needs an interactive terminal; omit --json".into());
            }
            return crate::cli::live::swarm(state, id.first().copied());
        }
        _ => return Err(USAGE.into()),
    }
    Ok(0)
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
    let (id, start) = match request_id {
        Some(id) => {
            let swarm_id = crate::ids::wire_id("swarm", &[&lead, &id]);
            (id, Some(swarm_id))
        }
        None => match existing_headless_lead(state, &lead)? {
            Some(swarm_id) => (
                crate::ids::wire_id("swarm-headless-retry", &[&swarm_id, &lead]),
                None,
            ),
            None => {
                let swarm_id = unique_id("swarm", &[&lead]);
                let id = unique_id("swarm-headless-start", &[&lead, &swarm_id]);
                (id, Some(swarm_id))
            }
        },
    };
    let request = crate::protocol::Request::new(
        id,
        langspan_core::Command::SwarmHeadless {
            session_id: lead.clone().into(),
            start,
        },
    );
    let response = crate::ipc::client::call(state, &request)?;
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

fn dashboard_swarms(state: &Path) -> Result<Vec<langspan_core::Swarm>, crate::Error> {
    let request = crate::protocol::Request::new(
        crate::ids::wire_id("swarm-read", &["dashboard"]),
        langspan_core::Command::Dashboard,
    );
    match crate::ipc::client::call(state, &request)?.outcome {
        langspan_core::Outcome::Dashboard { dashboard } => Ok(dashboard
            .swarms
            .into_iter()
            .map(|view| view.swarm)
            .collect()),
        langspan_core::Outcome::Error { message, .. } => Err(message.into()),
        other => Err(format!("unexpected reply: {other:?}").into()),
    }
}

fn existing_headless_lead(state: &Path, lead: &str) -> Result<Option<String>, crate::Error> {
    Ok(dashboard_swarms(state)?
        .into_iter()
        .find(|swarm| {
            swarm.headless
                && !swarm.stopped
                && swarm.ended.is_none()
                && swarm.members.iter().any(|member| {
                    member.reservation.lead
                        && member.reservation.session_id == lead
                        && member.state == langspan_core::SwarmMemberState::Joined
                })
        })
        .map(|swarm| swarm.swarm_id))
}

fn headless_swarm_for_session(state: &Path, session: &str) -> Result<String, crate::Error> {
    dashboard_swarms(state)?
        .into_iter()
        .find(|swarm| {
            swarm.headless
                && swarm
                    .members
                    .iter()
                    .any(|member| member.reservation.session_id == session)
        })
        .map(|swarm| swarm.swarm_id)
        .ok_or_else(|| {
            "Run swarm end from the joined lead's pane, or pass a headless swarm lead's --session."
                .into()
        })
}

fn check_stop_caller(state: &Path) -> Result<(), crate::Error> {
    if std::env::var_os("LANGSPAN_SWARM_MEMBER").is_some() {
        return Err(
            "Only the owner can stop a swarm. Use the control pane or your own terminal.".into(),
        );
    }
    #[cfg(unix)]
    {
        let caller = crate::process::ancestors(64, crate::process::STOP_LISTING_TIMEOUT)
            .ok_or("Cannot verify the caller's process identity for swarm stop.")?;
        let bindings = crate::ipc::client::full_state(state)?;
        if let Some(binding) = bindings
            .session_liveness()
            .values()
            .find(|b| caller.contains(&b.process))
        {
            let session = &binding.session_id;
            return Err(format!(
                "Only the owner can stop a swarm. Session {session} cannot stop it."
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
        Err(_) => id.and_then(|target| {
            dashboard_swarms(state)
                .ok()?
                .into_iter()
                .find(|swarm| swarm.headless && swarm.swarm_id == target)
                .map(|swarm| swarm.swarm_id)
        }),
    };
    let Some(swarm_id) = swarm_id else {
        return Ok(None);
    };
    check_stop_caller(state)?;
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
        Err(_) => headless_swarm_for_session(state, &by)?,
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

fn show_return(state: &Path, workspace: &str, id: Option<&str>) -> Result<(), crate::Error> {
    if let Some(destination) = swarm::return_to_swarm(state, workspace, id)? {
        println!("{destination}");
    }
    Ok(())
}
