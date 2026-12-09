#![allow(dead_code)]

/// Waits for `ready` to return `Ok`, looking every 20 ms, and returns its
/// value. After `limit` it fails, naming `what` it waited for and the last
/// `Err` it saw. Use it, not a fixed sleep, before an assertion (issue
/// #310): it ends once the condition holds, and on a loaded machine it waits
/// up to the whole limit instead of a guess.
#[track_caller]
pub fn wait_for<T>(
    what: &str,
    limit: std::time::Duration,
    mut ready: impl FnMut() -> Result<T, String>,
) -> T {
    let deadline = std::time::Instant::now() + limit;
    loop {
        match ready() {
            Ok(value) => return value,
            Err(seen) => assert!(
                std::time::Instant::now() < deadline,
                "waited {limit:?} for {what}; last saw: {seen}"
            ),
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// As [`wait_for`], for a condition with nothing to report.
#[track_caller]
pub fn wait_until(what: &str, limit: std::time::Duration, mut done: impl FnMut() -> bool) {
    wait_for(what, limit, || {
        if done() {
            Ok(())
        } else {
            Err("not yet".into())
        }
    });
}

#[cfg(unix)]
pub fn fixture_entered(state: &std::path::Path, name: &str) -> std::path::PathBuf {
    let path = state.join(name);
    wait_until(name, std::time::Duration::from_secs(30), || path.exists());
    path
}

#[cfg(unix)]
pub fn release_fixture(path: &std::path::Path) {
    std::os::unix::net::UnixDatagram::unbound()
        .unwrap()
        .send_to(b"release", path)
        .unwrap();
}

/// Checks that `holds` stays true for the whole `period`, looking every
/// 20 ms, and fails the first time it doesn't, naming `what`. This is for a
/// test whose subject is that something does not happen within a stated
/// time, such as no second run or no fetch during a back-off: the period is
/// part of the assertion. Wait for a positive sign first where there is one.
#[track_caller]
pub fn holds_for(what: &str, period: std::time::Duration, mut holds: impl FnMut() -> bool) {
    let started = std::time::Instant::now();
    loop {
        assert!(
            holds(),
            "{what}: no longer true {:?} into the {period:?} it must hold for",
            started.elapsed()
        );
        if started.elapsed() >= period {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// Waits until `sample` has returned the same value for `quiet`, and returns
/// that value: for a count a burst of activity raises, read once the burst
/// is over. Fails after `limit` if it never stays still that long.
#[track_caller]
pub fn settles<T: PartialEq + std::fmt::Debug>(
    what: &str,
    quiet: std::time::Duration,
    limit: std::time::Duration,
    mut sample: impl FnMut() -> T,
) -> T {
    let deadline = std::time::Instant::now() + limit;
    let mut value = sample();
    let mut since = std::time::Instant::now();
    loop {
        std::thread::sleep(std::time::Duration::from_millis(20));
        let now = sample();
        if now != value {
            assert!(
                std::time::Instant::now() < deadline,
                "{what} was still changing after {limit:?}: {now:?}"
            );
            value = now;
            since = std::time::Instant::now();
        } else if since.elapsed() >= quiet {
            return value;
        }
    }
}

/// Waits until the wall clock reaches the next whole second: for a test of
/// a window given in RFC 3339 to the second, so what happened before the
/// call falls in an earlier second than what happens after it.
pub fn next_wall_second() {
    let second = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
    };
    let start = second();
    wait_until(
        "the wall clock's next second",
        std::time::Duration::from_secs(5),
        || second() > start,
    );
}
