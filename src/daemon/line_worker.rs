use super::{
    host_worker::panic_in_thread_for_test,
    unix::{Activity, Job, ask},
};
use std::{path::PathBuf, sync::mpsc, time::Duration};

pub(super) fn start_line_worker(
    sender: mpsc::Sender<Job>,
    directory: PathBuf,
    activity: Activity,
) -> std::io::Result<()> {
    const EVERY: Duration = Duration::from_millis(500);
    let bell = crate::ownership::own_folder::Bell::hang(&directory);
    let mut keeper = crate::checks::landing::Keeper::new(directory);
    let state = move |sessions: &std::collections::BTreeSet<&str>| {
        let read = |command| {
            ask(&sender, "read".into(), command)
                .ok_or_else(|| crate::ipc::client::ClientError::Unavailable("no answer".into()))
        };
        let kinds = ["session_liveness", "activity"];
        crate::ipc::client::records_of(&kinds, sessions, read).ok()
    };
    let work = move || {
        panic_in_thread_for_test();
        loop {
            if keeper.look() {
                activity.touch();
            }
            keeper.clear(&state);
            bell.wait(EVERY);
        }
    };
    let thread = std::thread::Builder::new().name("langspan-line".into());
    thread.spawn(work).map(drop)
}
