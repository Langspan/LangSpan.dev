//! `langspan daemon` and `mcp`: the long-running servers.

use langspan::cli::setup::start_coordinator;
use std::path::PathBuf;

/// `daemon`: the local coordinator, in the foreground.
pub(crate) async fn daemon(state_dir: PathBuf) -> Result<u8, langspan::Error> {
    langspan::daemon::run(state_dir).await?;
    Ok(0)
}

/// `mcp`: MCP over stdin/stdout, with the coordinator started first.
pub(crate) async fn mcp(state_dir: PathBuf) -> Result<u8, langspan::Error> {
    let dir = state_dir.clone();
    tokio::task::spawn_blocking(move || {
        start_coordinator(
            &dir,
            std::time::Instant::now() + std::time::Duration::from_secs(2),
        )
    })
    .await?;
    langspan::mcp::serve(state_dir).await?;
    Ok(0)
}
