//! The golden stores (`tests/fixtures/store-<release>/`, ADR 0015) replayed
//! through the core: each store's events fold to the state committed beside
//! it, `<store>.state.json`. The events are applied as the store recovers
//! them, in sequence order, with the core's `apply`; opening a `Store`
//! would add a boot stamped with this run's clock. A change to the state is
//! accepted as tests/support/snapshot.rs says.

// Shared with the core's replay test, which uses `check`; this one compares
// every store before failing, with `differs`.
#[allow(dead_code)]
#[path = "../crates/langspan-core/tests/support/snapshot.rs"]
mod snapshot;

#[path = "support/releases.rs"]
mod releases;

use langspan_core::{Event, State, apply};
use rusqlite::{Connection, OpenFlags};
use std::fs;
use std::path::{Path, PathBuf};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

/// Every golden store, in path order.
fn stores() -> Vec<PathBuf> {
    let mut stores = Vec::new();
    for release in fs::read_dir(fixtures()).expect("read tests/fixtures") {
        let release = release.expect("list tests/fixtures").path();
        if !release.is_dir() {
            continue;
        }
        for file in fs::read_dir(&release).expect("read a release's fixtures") {
            let file = file.expect("list a release's fixtures").path();
            if file.extension().is_some_and(|e| e == "sqlite3") {
                stores.push(file);
            }
        }
    }
    stores.sort();
    stores
}

/// `store`'s events folded into a state. The store is opened read-only and
/// never written: the fixture stays as its release left it.
fn replay(store: &Path) -> State {
    let name = store.strip_prefix(fixtures()).unwrap_or(store).display();
    let connection = Connection::open_with_flags(store, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap_or_else(|e| panic!("{name} does not open: {e}"));
    let mut statement = connection
        .prepare("SELECT seq, event_json FROM events ORDER BY seq")
        .unwrap_or_else(|e| panic!("{name} has no event log: {e}"));
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })
        .unwrap_or_else(|e| panic!("{name}: the events cannot be read: {e}"));
    let mut state = State::default();
    for row in rows {
        let (seq, json) = row.unwrap_or_else(|e| panic!("{name}: an event cannot be read: {e}"));
        let event: Event = serde_json::from_str(&json)
            .unwrap_or_else(|e| panic!("{name}: event {seq} does not parse: {e}"));
        apply(&mut state, &event)
            .unwrap_or_else(|e| panic!("{name}: event {seq} does not apply: {e}"));
    }
    state
}

/// The released versions, from the changelog's headings
/// (`## [0.4.0](...) (date)`, or `## 0.1.0 (date)` for the first).
fn released() -> Vec<String> {
    let changelog = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("CHANGELOG.md"))
        .expect("read CHANGELOG.md");
    changelog
        .lines()
        .filter_map(|line| line.strip_prefix("## "))
        .map(|heading| {
            let version = heading.trim_start_matches('[');
            version[..version.find([']', ' ']).unwrap_or(version.len())].to_string()
        })
        .collect()
}

/// The oldest release whose stores this build opens
/// (`MIN_COMPATIBLE_STORE_TEXT`, `src/store.rs`).
const FLOOR: &str = "0.53.0";

/// The releases before [`FLOOR`] whose stores are kept. Upgraded stores still
/// hold events those releases wrote, so each kept one has an event shape, a
/// status word or a table layout that no other store has, or a test names it.
const KEPT_BEFORE_FLOOR: [&str; 8] = [
    "0.1.0", "0.2.0", "0.9.1", "0.10.0", "0.13.0", "0.16.2", "0.30.0", "0.52.0",
];

/// Whether `release` must have a store directory: every one from [`FLOOR`]
/// on, and those of [`KEPT_BEFORE_FLOOR`].
fn keeps_stores(release: &str) -> bool {
    releases::required(FLOOR, release) || KEPT_BEFORE_FLOOR.contains(&release)
}

/// The releases that need a store directory and have none: `current`, the
/// version the manifest names, and every older one. The release pull request
/// carries its own stores (issue #566, ADR 0058, `support/releases.rs`).
fn missing_stores<'a>(
    releases: &'a [String],
    current: &str,
    has_directory: impl Fn(&str) -> bool,
) -> Vec<&'a String> {
    releases
        .iter()
        .filter(|release| releases::required(release, current))
        .filter(|release| !has_directory(release))
        .collect()
}

fn versions(list: &[&str]) -> Vec<String> {
    list.iter().map(|v| v.to_string()).collect()
}

/// ADR 0058: a release PR, and main once 0.9.0 is published, carry 0.9.0,
/// and the release PR carries its stores: a 0.9.0 without them is missing,
/// as is an older release without them.
#[test]
fn the_version_being_released_needs_its_stores() {
    let releases = versions(&["0.9.0", "0.8.0", "0.7.0"]);
    let missing = missing_stores(&releases, "0.9.0", |r| r == "0.8.0");
    assert_eq!(missing, ["0.9.0", "0.7.0"]);
}

/// The next release PR, at 0.10.0, needs the 0.9.0 stores as well as its own.
#[test]
fn the_next_release_pr_needs_the_previous_release_stores() {
    let releases = versions(&["0.10.0", "0.9.0", "0.8.0"]);
    let missing = missing_stores(&releases, "0.10.0", |r| r != "0.9.0");
    assert_eq!(missing, ["0.9.0"]);
}

/// Only a release before the floor can go without stores, and not a kept one.
#[test]
fn every_release_from_the_floor_on_and_each_kept_one_needs_its_stores() {
    for release in ["0.53.0", "0.53.1", "0.70.0", "0.100.0", "1.0.0"] {
        assert!(keeps_stores(release), "{release}");
    }
    for release in KEPT_BEFORE_FLOOR {
        assert!(keeps_stores(release), "{release}");
    }
    for release in ["0.3.0", "0.9.0", "0.52.1"] {
        assert!(!keeps_stores(release), "{release}");
    }
}

/// A release that changed nothing the store holds still gets its own
/// directory: the check is then mechanical, and a release cannot be missed.
/// The version the manifest names is asked for one too: the release
/// workflow pushes it to the release pull request (ADR 0058).
#[test]
fn every_release_has_a_golden_store_directory() {
    let releases = released();
    let manifest = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join(".release-please-manifest.json"),
    )
    .expect("read .release-please-manifest.json");
    let current: serde_json::Value = serde_json::from_str(&manifest).expect("the manifest parses");
    let current = current["."].as_str().expect("the manifest names a version");
    assert!(
        releases.iter().any(|release| release == current),
        "CHANGELOG.md has no heading for {current}, the version .release-please-manifest.json names"
    );
    for kept in KEPT_BEFORE_FLOOR {
        assert!(
            releases.iter().any(|release| release == kept),
            "CHANGELOG.md has no heading for {kept}, whose stores are kept"
        );
    }
    let releases: Vec<String> = releases
        .into_iter()
        .filter(|release| keeps_stores(release))
        .collect();
    let missing = missing_stores(&releases, current, |release| {
        fixtures().join(format!("store-{release}")).is_dir()
    });
    assert!(
        missing.is_empty(),
        "no golden stores for release {missing:?}: wait for the release workflow to push them \
         to the release pull request, or write them with \
         `bash scripts/release-fixtures.sh VERSION` (docs/development-process.md, Releases)"
    );
}

#[test]
fn every_golden_store_replays_to_its_committed_state() {
    let stores = stores();
    assert!(stores.len() >= 2, "the golden stores are missing");
    let differences: Vec<String> = stores
        .iter()
        .filter_map(|store| {
            let snapshot = store.with_extension("state.json");
            snapshot::differs(&snapshot, &snapshot::state_json(&replay(store)))
        })
        .collect();
    assert!(differences.is_empty(), "{}", differences.join("\n\n"));
}
