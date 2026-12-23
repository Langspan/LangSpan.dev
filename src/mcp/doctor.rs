use super::observe::DoctorArgs;
use crate::install::user_install::detect::UserHome;
use rmcp::model::CallToolResult;
use std::path::{Path, PathBuf};

pub type DoctorReader =
    fn(&Path, Option<&Path>, &UserHome) -> Result<Vec<(bool, String)>, crate::Error>;

pub(super) async fn reply(
    findings: DoctorReader,
    dir: PathBuf,
    args: DoctorArgs,
) -> CallToolResult {
    let offset = usize::try_from(args.offset.unwrap_or(0)).unwrap_or(usize::MAX);
    let found = tokio::task::spawn_blocking(move || {
        let home = UserHome::new(None)?;
        findings(&dir, args.root.as_deref().map(Path::new), &home)
    })
    .await;
    super::frame::doctor_reply(
        found,
        offset,
        "read",
        crate::person::diagnostics::findings_json,
    )
}
