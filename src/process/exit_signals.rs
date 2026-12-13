use signal_hook::{
    consts::{SIGHUP, SIGINT, SIGTERM},
    flag,
};
use std::{
    io,
    sync::{
        Arc, LazyLock, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

struct Signals {
    registered: usize,
    screens: usize,
    outside_screen: Arc<AtomicBool>,
    requested: Arc<AtomicBool>,
    cause: Arc<AtomicUsize>,
}

fn signals() -> MutexGuard<'static, Signals> {
    static SIGNALS: LazyLock<Mutex<Signals>> = LazyLock::new(|| {
        Mutex::new(Signals {
            registered: 0,
            screens: 0,
            outside_screen: Arc::new(AtomicBool::new(true)),
            requested: Arc::new(AtomicBool::new(false)),
            cause: Arc::new(AtomicUsize::new(0)),
        })
    });
    SIGNALS.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) struct ExitSignals {
    requested: Arc<AtomicBool>,
    cause: Arc<AtomicUsize>,
}

impl ExitSignals {
    pub(crate) fn install() -> io::Result<Self> {
        let mut state = signals();
        for signal in [SIGHUP, SIGINT, SIGTERM].into_iter().skip(state.registered) {
            // Removing the last signal-hook action leaves its dispatcher installed.
            // Reproduce the CLI's default disposition outside an interactive screen.
            flag::register_conditional_default(signal, Arc::clone(&state.outside_screen))?;
            flag::register(signal, Arc::clone(&state.requested))?;
            flag::register_usize(
                signal,
                Arc::clone(&state.cause),
                usize::try_from(signal).unwrap_or(0),
            )?;
            state.registered += 1;
        }
        if state.screens == 0 {
            state.requested.store(false, Ordering::SeqCst);
            state.cause.store(0, Ordering::SeqCst);
            state.outside_screen.store(false, Ordering::SeqCst);
        }
        state.screens += 1;
        Ok(Self {
            requested: Arc::clone(&state.requested),
            cause: Arc::clone(&state.cause),
        })
    }

    pub(crate) fn requested(&self) -> bool {
        self.requested.load(Ordering::Relaxed)
    }

    pub(crate) fn signal(&self) -> Option<i32> {
        let value = self.cause.load(Ordering::Acquire);
        i32::try_from(value).ok().filter(|signal| *signal > 0)
    }
}

impl Drop for ExitSignals {
    fn drop(&mut self) {
        let mut state = signals();
        state.screens -= 1;
        if state.screens == 0 {
            state.outside_screen.store(true, Ordering::SeqCst);
        }
    }
}
