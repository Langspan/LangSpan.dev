use super::{
    host_worker::panic_in_thread_for_test,
    unix::{Job, ask, now_ms},
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

pub(super) fn start_line_workers(
    sender: mpsc::Sender<Job>,
    directory: PathBuf,
    is_landing: Arc<AtomicBool>,
) -> std::io::Result<()> {
    const EVERY: Duration = Duration::from_millis(500);
    let bell = crate::ownership::own_folder::Bell::hang(&directory);
    let mut keeper = crate::checks::landing::Keeper::new(directory.clone());
    let mut tidier = crate::shell::tidy::EditTidier::new(directory.clone());
    let mut clearer = crate::checks::landing::Clearer::new(directory);
    let asker = sender.clone();
    let state = move |sessions: &std::collections::BTreeSet<&str>| {
        let read = |command| {
            ask(&asker, "read".into(), command)
                .ok_or_else(|| crate::ipc::client::ClientError::Unavailable("no answer".into()))
        };
        let kinds = ["session_liveness", "activity"];
        crate::ipc::client::records_of(&kinds, sessions, read).ok()
    };
    let whole = move || {
        let (reply, receive) = tokio::sync::oneshot::channel();
        let request = crate::protocol::Request::new("read", langspan_core::Command::Status);
        let mut job = Job::new(request, tokio::sync::oneshot::channel().0);
        job.snapshot = Some(reply);
        sender.send(job).ok()?;
        receive.blocking_recv().ok()
    };
    let land = move || {
        panic_in_thread_for_test();
        loop {
            is_landing.store(keeper.look(), Ordering::Relaxed);
            bell.wait(EVERY);
        }
    };
    let clear = move || {
        panic_in_thread_for_test();
        loop {
            tidier.tidy(crate::shell::Clocks::now());
            clearer.clear(now_ms(), &state, &whole);
            crate::process::bounded::wait_for_deadline(Instant::now() + EVERY);
        }
    };
    let thread = |name: &str| std::thread::Builder::new().name(name.into());
    thread("langspan-line").spawn(land)?;
    thread("langspan-clear").spawn(clear).map(drop)
}
