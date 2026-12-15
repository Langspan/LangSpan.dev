//! `langspan daemon` and `mcp`: the long-running servers.

use langspan::cli::options::no_unused_options;
use langspan::cli::setup::start_coordinator;
use std::{collections::BTreeMap, path::PathBuf};

/// `daemon`: the local coordinator, in the foreground.
pub(crate) async fn daemon(
    state_dir: PathBuf,
    options: &BTreeMap<String, String>,
) -> Result<u8, langspan::Error> {
    no_unused_options(options)?;
    langspan::daemon::run(state_dir).await?;
    Ok(0)
}

pub(crate) async fn wcp(
    state_dir: PathBuf,
    options: &BTreeMap<String, String>,
) -> Result<u8, langspan::Error> {
    no_unused_options(options)?;
    tokio::task::spawn_blocking(move || {
        langspan::daemon::serve_wcp_stdio(
            &state_dir,
            std::io::stdin().lock(),
            std::io::stdout().lock(),
        )
    })
    .await??;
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
