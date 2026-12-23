//! Properties of `Tmux::visit`, the return to a swarm's window (issue
//! #1315). Compiled into the library's tests from `src/tmux/handoff.rs`.
//!
//! - The return finds the swarm's window exactly when an open pane carries
//!   the swarm's own tag, whatever tag the other panes inherit, whatever
//!   their order and whichever panes closed since they were listed.
//!
//! `tmux` here is `tmux.sh`, which answers from files, as tmux 3.2 and later
//! answer: a listing shows each pane's own tag or else the inherited one,
//! and only `show-options -p` tells them apart. The real tmux behaves so in
//! `visit_skips_an_inherited_tag_on_an_earlier_pane` beside the code.

use super::{SwarmTarget, SwarmTerminal, Tmux, TmuxEnv, Visit};
use crate::process::terminal_scratch::{self as scratch, Scratch};
use proptest::prelude::*;
use std::{fs, os::unix::fs::symlink, path::Path, time::Duration};

fn config() -> ProptestConfig {
    scratch::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/terminal_panes.txt"
        ),
        32,
    )
}

const SWARM: &str = "s1";
const SOCKET: &str = "/tmp/fixture/default";

/// A pane's own tag, and below the inherited one: mostly the values that
/// put a pane listed as the swarm's before the one that is.
fn own_tag() -> impl Strategy<Value = Option<&'static str>> {
    prop_oneof![2 => Just(None), 2 => Just(Some(SWARM)), 1 => Just(Some("s2"))]
}

fn inherited_tag() -> impl Strategy<Value = Option<&'static str>> {
    prop_oneof![1 => Just(None), 4 => Just(Some(SWARM)), 1 => Just(Some("s2"))]
}

#[derive(Debug, Clone)]
struct Pane {
    own: Option<&'static str>,
    closed_since_listing: bool,
}

fn panes() -> impl Strategy<Value = Vec<Pane>> {
    let pane =
        (own_tag(), prop::bool::weighted(0.25)).prop_map(|(own, closed_since_listing)| Pane {
            own,
            closed_since_listing,
        });
    prop::collection::vec(pane, 2..=5)
}

fn write_server(dir: &Path, panes: &[Pane], inherited: Option<&str>) {
    let _ = fs::remove_dir_all(dir);
    fs::create_dir_all(dir).unwrap();
    let (mut listed, mut open) = (String::new(), String::new());
    for (n, pane) in panes.iter().enumerate() {
        let shown = pane.own.or(inherited).unwrap_or("");
        listed += &format!("{SOCKET}\t%{n}\t{shown}\n");
        if !pane.closed_since_listing {
            open += &format!("%{n}\n");
            let own = pane.own.map(|tag| format!("{tag}\n")).unwrap_or_default();
            fs::write(dir.join(format!("pane%{n}")), own).unwrap();
        }
    }
    fs::write(dir.join("listed"), listed).unwrap();
    fs::write(dir.join("open"), open).unwrap();
}

#[test]
fn a_return_finds_the_window_exactly_when_an_open_pane_has_the_swarms_own_tag() {
    let scratch = Scratch::new();
    let dir = scratch.path().join("server");
    let tmux = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/properties/terminal/tmux.sh"
    );
    symlink(tmux, scratch.path().join("tmux")).unwrap();
    let env = TmuxEnv {
        tmux: None,
        tmux_pane: None,
        tmux_tmpdir: Some(dir.clone()),
        home: Some(scratch.path().to_owned()),
        path: Some(scratch.path().into()),
        #[cfg(debug_assertions)]
        call_timeout: Some(Duration::from_secs(20)),
    };
    let control = prop::option::of(any::<prop::sample::Index>());
    proptest!(config(), |(panes in panes(), inherited in inherited_tag(), control in control)| {
        write_server(&dir, &panes, inherited);
        let control = control.map_or(99, |index| index.index(panes.len()));
        let terminal = SwarmTerminal {
            target: SwarmTarget::Enclosing { session_id: "$1".into() },
            socket_path: SOCKET.into(),
            control_pane: format!("%{control}"),
            window_id: "@1".into(),
        };
        let swarm_is_there = panes
            .iter()
            .any(|pane| pane.own == Some(SWARM) && !pane.closed_since_listing);
        match Tmux::recorded(&terminal, &env).visit(&terminal, SWARM, &env) {
            Ok(Visit::Destination(_)) => {
                prop_assert!(swarm_is_there, "found a swarm that is not there");
            }
            Ok(_) => prop_assert!(false, "the caller is outside tmux"),
            Err(error) => {
                prop_assert!(!swarm_is_there, "refused the swarm's own window: {}", error);
                prop_assert!(error.to_string().contains("Cannot confirm"), "{}", error);
            }
        }
    });
}
