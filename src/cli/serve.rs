//! `langspan mcp`: MCP over stdin/stdout, with the coordinator started first.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub(crate) async fn mcp(
    state_dir: PathBuf,
    start: fn(&Path, Instant) -> bool,
) -> Result<u8, crate::Error> {
    let dir = state_dir.clone();
    tokio::task::spawn_blocking(move || start(&dir, Instant::now() + Duration::from_secs(2)))
        .await?;
    crate::mcp::serve(state_dir).await?;
    Ok(0)
}
