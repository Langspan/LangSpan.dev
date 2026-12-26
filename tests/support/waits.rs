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

pub fn until_there(file: &str) -> String {
    format!(
        "awaited=\"{file}\"; while [ -d \"${{awaited%/*}}\" ] && [ ! -e \"$awaited\" ]; do sleep 0.1; done"
    )
}

#[cfg(unix)]
pub fn fixture_entered(state: &std::path::Path, name: &str) -> std::path::PathBuf {
    let path = state.join(name);
    let gate = std::os::unix::net::UnixDatagram::unbound().unwrap();
    let listens = || gate.connect(&path).is_ok();
    wait_until(name, std::time::Duration::from_secs(30), listens);
    path
}

#[cfg(unix)]
pub fn release_fixture(path: &std::path::Path) {
    std::os::unix::net::UnixDatagram::unbound()
        .unwrap()
        .send_to(b"release", path)
        .unwrap();
}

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
