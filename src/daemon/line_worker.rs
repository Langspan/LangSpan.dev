use super::{
    host_worker::panic_in_thread_for_test,
    unix::{Job, ask},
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
    sender: mpsc::SyncSender<Job>,
    directory: PathBuf,
    is_landing: Arc<AtomicBool>,
) -> std::io::Result<()> {
    const EVERY: Duration = Duration::from_millis(500);
    let mut keeper = crate::checks::landing::Keeper::new(directory.clone());
    let mut clearer = crate::checks::landing::Clearer::new(directory);
    let state = move || {
        let read = |command| {
            ask(&sender, "read".into(), command)
                .ok_or_else(|| crate::ipc::client::ClientError::Unavailable("no answer".into()))
        };
        let needed = ["activity", "session_liveness"];
        Some(crate::ipc::client::status_with(read, &needed).ok()?.0)
    };
    let rest = || crate::process::bounded::wait_for_deadline(Instant::now() + EVERY);
    let land = move || {
        panic_in_thread_for_test();
        loop {
            is_landing.store(keeper.look(), Ordering::Relaxed);
            rest();
        }
    };
    let clear = move || {
        panic_in_thread_for_test();
        loop {
            clearer.clear(&state);
            rest();
        }
    };
    let thread = |name: &str| std::thread::Builder::new().name(name.into());
    thread("langspan-line").spawn(land)?;
    thread("langspan-clear").spawn(clear).map(drop)
}
