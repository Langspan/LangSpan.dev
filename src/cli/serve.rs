//! `langspan dashboard`, `daemon` and `mcp`: the long-running servers.

use langspan::cli::options::no_unused_options;
use langspan::cli::setup::start_coordinator;
use std::{collections::BTreeMap, path::PathBuf};

pub(crate) async fn dashboard(
    _state_dir: PathBuf,
    mut options: BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    if let Some(value) = options.remove("--listen") {
        value.parse::<std::net::SocketAddr>().map_err(|_| {
            format!(
                "--listen must be an IP address and port, such as 127.0.0.1:{}",
                langspan::dashboard::DEFAULT_PORT
            )
        })?;
    }
    if let Some(joined) = options.remove("--allow-host") {
        for raw in joined.split('\n') {
            if raw.is_empty() || raw.contains("://") || raw.bytes().any(|b| b <= b' ' || b >= 0x7f)
            {
                return Err(format!(
                    "--allow-host {raw:?} must be a host name or host:port without http:// or https://"
                )
                .into());
            }
        }
    }
    for flag in [
        "--open",
        "--allow-network",
        "--demo",
        "--token-file",
        "--root",
        "--onto",
        "--replay",
    ] {
        options.remove(flag);
    }
    no_unused_options(&options)?;
    if json {
        return Err("--json is not valid for `dashboard`; use `langspan status --json` or `langspan watch --ndjson`".into());
    }
    println!("{}", langspan::dashboard::retired_notice());
    Ok(0)
}

/// `daemon`: the local coordinator, in the foreground.
pub(crate) async fn daemon(
    state_dir: PathBuf,
    options: &BTreeMap<String, String>,
) -> Result<u8, langspan::Error> {
    no_unused_options(options)?;
    langspan::daemon::run(state_dir).await?;
    Ok(0)
}

/// `mcp`: MCP over stdin/stdout, with the coordinator started first.
pub(crate) async fn mcp(
    state_dir: PathBuf,
    mut options: BTreeMap<String, String>,
) -> Result<u8, langspan::Error> {
    let list = langspan::mcp::ToolList::parse(
        options.remove("--tools").as_deref(),
        options.remove("--host").as_deref(),
    )?;
    let accept_push = match options.remove("--accept-push").as_deref() {
        None | Some("off") => false,
        Some("on") => true,
        Some(other) => return Err(format!("--accept-push takes on or off, not {other:?}").into()),
    };
    no_unused_options(&options)?;
    let dir = state_dir.clone();
    tokio::task::spawn_blocking(move || {
        start_coordinator(
            &dir,
            std::time::Instant::now() + std::time::Duration::from_secs(2),
        )
    })
    .await?;
    langspan::mcp::serve(
        state_dir,
        list,
        accept_push,
        langspan::cli::doctor::findings,
    )
    .await?;
    Ok(0)
}
