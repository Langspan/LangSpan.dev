//! The coordinator's socket is absent or owner-only at every moment (issue
//! #205). Compiled into the library's tests from `src/daemon/endpoint.rs`,
//! as binding is private to the coordinator.

use super::*;
use crate::fs::core_scratch;
use proptest::prelude::*;
use std::os::unix::fs::MetadataExt;
use std::sync::atomic::{AtomicBool, Ordering};

proptest! {
    #![proptest_config(core_scratch::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/core_endpoint.txt"
        ),
        32,
    ))]

    /// A client watching from before the bind never sees a wider mode, and
    /// the first socket it sees takes its connection.
    #[test]
    fn a_client_never_sees_the_socket_wider_than_its_owner(
        left_behind in prop::sample::subsequence(vec!["daemon.sock", "daemon.bind"], 0..=2),
        binds in 1..6_usize,
    ) {
        use std::os::unix::fs::PermissionsExt;
        let scratch = core_scratch::Scratch::new();
        let directory = scratch.path();
        for name in left_behind {
            let path = directory.join(name);
            drop(std::os::unix::net::UnixListener::bind(&path).unwrap());
            let mode = std::fs::Permissions::from_mode(0o600);
            std::fs::set_permissions(&path, mode).unwrap();
        }
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .build()
            .unwrap();
        let _entered = runtime.enter();
        let socket = directory.join("daemon.sock");
        let (watching, done) = (AtomicBool::new(false), AtomicBool::new(false));
        let widest = std::thread::scope(|scope| {
            let watcher = scope.spawn(|| {
                let mut widest = 0;
                while !done.load(Ordering::SeqCst) {
                    if let Ok(seen) = std::fs::symlink_metadata(&socket) {
                        widest |= seen.mode() & 0o077;
                    }
                    watching.store(true, Ordering::SeqCst);
                }
                widest
            });
            while !watching.load(Ordering::SeqCst) {
                std::thread::yield_now();
            }
            let mut connected = true;
            for _ in 0..binds {
                let listener = Listener::bind(directory).unwrap();
                connected &= std::os::unix::net::UnixStream::connect(&socket).is_ok();
                drop(listener);
            }
            done.store(true, Ordering::SeqCst);
            assert!(connected, "a bound socket refused a client");
            watcher.join().unwrap()
        });
        prop_assert_eq!(widest, 0, "daemon.sock was open to others: {:03o}", widest);
    }
}
