use super::observe::DoctorArgs;
use crate::install::user_install::detect::UserHome;
use rmcp::model::CallToolResult;
use std::path::{Path, PathBuf};

pub type DoctorReader =
    fn(&Path, Option<&Path>, &UserHome) -> Result<Vec<(bool, String)>, crate::Error>;

pub(super) async fn reply(
    findings: DoctorReader,
    dir: PathBuf,
    cwd: Option<PathBuf>,
    args: DoctorArgs,
) -> CallToolResult {
    #[cfg(unix)]
    if let Some(hosts) = args.swarm {
        let found = tokio::task::spawn_blocking(move || {
            let cwd = args.root.map(PathBuf::from).or(cwd);
            let cwd = cwd.ok_or("Name the workspace in root.")?;
            crate::swarm::launch::check(&dir, &cwd, &hosts)
        })
        .await;
        return match found.map_err(crate::Error::from).flatten() {
            Ok(found) => CallToolResult::structured(found),
            Err(error) => CallToolResult::structured_error(serde_json::json!({
                "type": "adapter_error",
                "code": "swarm_check_failed",
                "message": format!("{error}. Nothing was changed."),
            })),
        };
    }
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
