//! Properties of the coordinator's check on its own state directory (issue
//! #239). Compiled into the library's tests from `src/daemon.rs`. That the
//! process then exits is `tests/coordinator/coordinator_lifetime.rs`.
//!
//! - The coordinator keeps serving exactly while the directory it started
//!   with is at its path and open to its owner alone; otherwise it knows
//!   which of the three went wrong.

use super::StateAnchor;
use crate::process::terminal_scratch::{self as scratch, Scratch};
use proptest::prelude::*;
use std::{fs, os::unix::fs::PermissionsExt};

fn config() -> ProptestConfig {
    scratch::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/terminal_state_anchor.txt"
        ),
        64,
    )
}

#[derive(Debug, Clone, Copy)]
enum Change {
    /// Moves the directory away, or back if it is away and nothing is there.
    Move,
    /// Another folder, owner-only, is made at the path if nothing is there.
    /// The first one still exists, so their identities differ.
    Another,
    /// Sets the mode of whatever is at the path.
    Mode(u32),
    /// Writes a file in whatever is at the path.
    Write,
}

fn changes() -> impl Strategy<Value = Vec<Change>> {
    let mode = prop::sample::select(vec![0o700, 0o750, 0o705, 0o770, 0o777, 0o701]);
    prop::collection::vec(
        prop_oneof![
            3 => Just(Change::Move),
            2 => Just(Change::Another),
            2 => mode.prop_map(Change::Mode),
            1 => Just(Change::Write),
        ],
        1..8,
    )
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum At {
    Nothing,
    Original,
    Other,
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn a_coordinator_serves_exactly_the_private_directory_it_started_with(changes in changes()) {
        let scratch = Scratch::new();
        let (path, away) = (scratch.path().join("state"), scratch.path().join("away"));
        let set_mode = |mode| fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        let make = || {
            fs::create_dir_all(&path).unwrap();
            set_mode(0o700);
        };
        make();
        let anchor = StateAnchor::of(&path).unwrap();
        let (mut at, mut original_mode) = (At::Original, 0o700);
        for change in changes {
            match (change, at) {
                (Change::Move, At::Original) => {
                    fs::rename(&path, &away).unwrap();
                    at = At::Nothing;
                }
                (Change::Move, At::Nothing) => {
                    fs::rename(&away, &path).unwrap();
                    at = At::Original;
                }
                (Change::Another, At::Nothing) => {
                    make();
                    at = At::Other;
                }
                (Change::Mode(mode), At::Original) => {
                    set_mode(mode);
                    original_mode = mode;
                }
                (Change::Mode(mode), At::Other) => set_mode(mode),
                (Change::Write, At::Original | At::Other) => {
                    fs::write(path.join("events"), b"x").unwrap();
                }
                _ => {}
            }
            let expected = match at {
                At::Nothing => Some("state_directory_removed"),
                At::Other => Some("state_directory_replaced"),
                At::Original if original_mode & 0o077 != 0 => Some("state_directory_not_private"),
                At::Original => None,
            };
            let reason = anchor.lost().map(|(reason, _)| reason);
            prop_assert_eq!(reason, expected, "after {:?}", change);
        }
    }
}
