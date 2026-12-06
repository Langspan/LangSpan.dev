use super::*;

fn inspect(parent: &Path) -> Result<Vec<PathBuf>, crate::Error> {
    let mut pending = Vec::new();
    if !parent.try_exists()? {
        return Ok(pending);
    }
    local::check_private_directory(parent)?;
    for entry in std::fs::read_dir(parent)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let dir = entry.path();
        let inspect = || -> Result<Option<PathBuf>, crate::Error> {
            local::check_private_directory(&dir)?;
            let lock = local::private_file(&dir.join("lock"), true)?;
            match lock.try_lock() {
                Err(std::fs::TryLockError::WouldBlock) => return Ok(None),
                result => result?,
            }
            let Some(root) = recovery::pending(&dir)? else {
                drop(lock);
                journal::expire_orphan(&dir)?;
                return Ok(None);
            };
            if !root.is_absolute()
                || directory(parent.parent().ok_or("missing state directory")?, &root) != dir
            {
                return Err("follower checkout does not match its journal".into());
            }
            Ok(Some(root))
        };
        match inspect() {
            Ok(Some(root)) => pending.push(root),
            Ok(None) => (),
            Err(error) => {
                eprintln!(
                    "could not check promotion deadline in {}: {error}",
                    entry.path().display()
                );
            }
        }
    }
    Ok(pending)
}

pub(crate) async fn monitor_deadlines(state: PathBuf, mut ticks: tokio::sync::watch::Receiver<()>) {
    let parent = state.join(DIR);
    while ticks.changed().await.is_ok() {
        let directory = parent.clone();
        match tokio::task::spawn_blocking(move || inspect(&directory)).await {
            Ok(Ok(roots)) => {
                for root in roots {
                    let state = state.clone();
                    tokio::task::spawn_blocking(move || {
                        if let Err(error) = follow_checkout(&state, &root, Mode::Supervisor) {
                            eprintln!("could not resume promotion in {}: {error}", root.display());
                        }
                    });
                }
            }
            Ok(Err(error)) => eprintln!("could not check promotion deadlines: {error}"),
            Err(error) => eprintln!("promotion deadline worker failed: {error}"),
        }
    }
}
