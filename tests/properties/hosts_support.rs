//! What the `hosts_*.rs` property modules share. The library's tests load it
//! once, from `src/hook.rs`, and the `properties` test binary once.

use proptest::prelude::ProptestConfig;
use proptest::test_runner::FileFailurePersistence;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// `cases` generated inputs, with failing ones saved to `regressions` (an
/// absolute path) and replayed first.
pub(crate) fn config(regressions: &'static str, cases: u32) -> ProptestConfig {
    ProptestConfig {
        cases,
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(regressions))),
        ..ProptestConfig::default()
    }
}

/// A temporary directory in canonical form, removed on drop.
pub(crate) struct Scratch(pub(crate) PathBuf);

impl Scratch {
    pub(crate) fn new(name: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("ls-prop-hosts-{name}-{}-{id}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Self(fs::canonicalize(&dir).unwrap())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
