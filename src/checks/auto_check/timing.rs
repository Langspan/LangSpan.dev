//! Quiet time before a check starts and the limit on rerunning a failed check.
use std::{
    path::Path,
    time::{Duration, Instant},
};

#[derive(Debug, Clone)]
#[cfg_attr(not(debug_assertions), derive(Copy))]
pub struct Timing {
    /// Quiet time after a session's last batch before a check starts.
    pub debounce: Duration,
    /// A failing run that took at most this long is run once more on the same tree.
    pub rerun_max: Duration,
    #[cfg(debug_assertions)]
    fixture: Option<(std::path::PathBuf, Instant, std::cell::Cell<u64>)>,
}

impl Timing {
    pub(crate) fn new(_state_dir: &Path, debounce_ms: u64, rerun_s: u64) -> Self {
        Self {
            debounce: Duration::from_millis(debounce_ms),
            rerun_max: Duration::from_secs(rerun_s),
            #[cfg(debug_assertions)]
            fixture: (crate::text::test_setting::var_os("LANGSPAN_TEST_AUTO_CHECK_CLOCK")
                .as_deref()
                == Some(std::ffi::OsStr::new("1")))
            .then(|| {
                (
                    _state_dir.join("debounce-clock"),
                    Instant::now(),
                    std::cell::Cell::new(0),
                )
            }),
        }
    }

    /// The fixture controls only the debounce clock of its own debug daemon.
    /// Git, process and transport deadlines use their regular clocks.
    pub(super) fn now(&self) -> Instant {
        #[cfg(debug_assertions)]
        if let Some((path, start, _)) = &self.fixture
            && let Ok(Some(bytes)) = crate::fs::local::read_private(path, 20)
            && let Ok(text) = std::str::from_utf8(&bytes)
            && let Ok(ms) = text.parse::<u64>()
            && let Some(tick) = start.checked_add(Duration::from_millis(ms))
        {
            return tick;
        }
        Instant::now()
    }

    pub(super) fn wait(&self, wait: Duration) -> Duration {
        #[cfg(debug_assertions)]
        if self.fixture.is_some() {
            return wait.min(Duration::from_millis(20));
        }
        wait
    }

    pub(super) fn batch_seen(&self) {
        #[cfg(debug_assertions)]
        if let Some((_, _, batches)) = &self.fixture {
            batches.set(batches.get() + 1);
        }
    }

    pub(super) fn checkpoint(&self, _now: Instant, _starts: u64) {
        #[cfg(debug_assertions)]
        if let Some((path, start, batches)) = &self.fixture {
            let tick = _now.duration_since(*start).as_millis();
            let checkpoint = format!("{tick} {} {_starts}", batches.get());
            if let Err(error) = crate::fs::local::replace_file(
                &path.with_extension("seen"),
                checkpoint.as_bytes(),
                false,
            ) {
                super::log("test_clock_checkpoint_failed", "", &error.to_string());
            }
        }
    }
}
