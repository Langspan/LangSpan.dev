use std::{
    io,
    time::{Duration, Instant},
};
use windows_sys::Win32::System::Threading::INFINITE;

/// Wait between retries while every pipe instance is busy during an async open.
const BUSY_RETRY: Duration = Duration::from_millis(20);

pub(super) async fn wait_for_busy_pipe(deadline: Instant) -> io::Result<()> {
    tokio::time::sleep(remaining(deadline)?.min(BUSY_RETRY)).await;
    Ok(())
}

pub(super) fn timed_out() -> io::Error {
    io::Error::new(
        io::ErrorKind::TimedOut,
        "the coordinator pipe's I/O deadline passed",
    )
}

pub(super) fn remaining(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|left| !left.is_zero())
        .ok_or_else(timed_out)
}

/// Milliseconds left before `deadline`, rounded up so a wait never ends
/// early, and kept below `INFINITE`.
pub(super) fn remaining_ms(deadline: Instant) -> io::Result<u32> {
    let left = remaining(deadline)?;
    let rounded = left.as_millis().saturating_add(1);
    Ok(u32::try_from(rounded).unwrap_or(INFINITE).min(INFINITE - 1))
}
