use super::{random_token, warn_log};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Child,
    sync::mpsc::{self, SyncSender},
    time::{Duration, Instant},
};

pub(super) struct Launch {
    parameter: String,
    seen: SyncSender<()>,
}

impl Launch {
    pub(super) fn observe(&self, query: &str) {
        if query.split('&').any(|part| part == self.parameter) {
            let _ = self.seen.try_send(());
        }
    }
}

struct RedirectFile(PathBuf);

impl Drop for RedirectFile {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_file(&self.0) {
            warn_log("dashboard_redirect_cleanup_failed", &error);
        }
    }
}

pub(super) fn open(
    state_dir: &Path,
    url: &str,
    start: impl FnOnce(&Path) -> Result<Child, crate::Error>,
) -> Result<Launch, crate::Error> {
    let id = random_token()?;
    let path =
        crate::fs::local::prepare_directory(state_dir)?.join(format!("dashboard-open-{id}.html"));
    let mut file = crate::fs::local::private_file(&path, true)?;
    let redirect = RedirectFile(path);
    let parameter = format!("launch={id}");
    let target = format!("{url}&amp;{parameter}");
    writeln!(
        file,
        "<!doctype html><meta charset=\"utf-8\"><meta name=\"referrer\" content=\"no-referrer\">\
         <meta http-equiv=\"refresh\" content=\"0; url={target}\"><title>LangSpan dashboard</title>\
         <a href=\"{target}\">Open the LangSpan dashboard</a>"
    )?;
    drop(file);
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut child = start(&redirect.0)?;
    let (seen, request) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("langspan-dashboard-open".into())
        .spawn(move || {
            if let Err(mpsc::RecvTimeoutError::Timeout) =
                request.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                warn_log(
                    "dashboard_redirect_expired",
                    &"no browser request within 30 seconds. Open the printed URL.",
                );
            }
            drop(redirect);
            let _ = child.wait();
        })?;
    Ok(Launch { parameter, seen })
}
