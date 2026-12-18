use super::faults::{FaultPoint, Faults, Injected, NoFaults, StoreEnv};
use super::*;
use rusqlite::OpenFlags;
use std::cell::Cell;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

const SEEDS: u64 = 16;
const CURRENT: &str = env!("CARGO_PKG_VERSION");
const POINTS: [FaultPoint; 4] = [
    FaultPoint::AfterWal,
    FaultPoint::AfterFreshSchema,
    FaultPoint::BetweenWriters,
    FaultPoint::BeforeBoot,
];
const PRE_FLOOR_FIXTURES: [&str; 4] = ["0.13.0", "0.16.2", "0.30.0", "0.52.0"];
const FIXTURES: [&str; 3] = ["0.53.0", "0.54.0", "0.55.0"];

struct SplitMix64(u64);

impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn pick<T: Clone>(&mut self, items: &[T]) -> T {
        items[self.below(items.len() as u64) as usize].clone()
    }
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str, seed: u64) -> Self {
        let path = std::env::temp_dir().join(format!(
            "langspan-store-sim-{name}-{seed}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct SimFaults {
    fire: Option<FaultPoint>,
    hit: Cell<bool>,
}

impl Faults for SimFaults {
    fn at(&self, point: FaultPoint) -> Result<(), Injected> {
        if self.fire == Some(point) {
            self.hit.set(true);
            return Err(Injected(point));
        }
        Ok(())
    }
}

fn next_version() -> String {
    let [major, minor, _] = release(CURRENT).unwrap();
    format!("{major}.{}.0", minor + 1)
}

fn open_as(path: &Path, build_version: &str, faults: &dyn Faults) -> StoreResult<Store> {
    Store::open_with(
        path,
        StoreEnv {
            wall_ms: Box::new(|| 1_000),
            clock_ms: || 0,
            faults,
            build_version,
        },
    )
}

fn register(store: &mut Store, id: &str) {
    let command = Command::WorkspaceRegister {
        workspace_id: id.into(),
        root: format!("/{id}"),
    };
    let execution = store.execute(id, &command, &command, 1).unwrap();
    assert!(!matches!(execution.outcome, Outcome::Error { .. }), "{id}");
}

fn fixture(version: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("tests/fixtures/store-{version}/alice.sqlite3"))
}

fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

fn file_bytes(path: &Path) -> [Option<Vec<u8>>; 3] {
    ["", "-wal", "-shm"].map(|suffix| fs::read(sidecar(path, suffix)).ok())
}

fn reader(path: &Path) -> Connection {
    Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap()
}

fn newest_writer(path: &Path) -> Option<String> {
    reader(path)
        .query_row("SELECT version FROM newest_writer", [], |row| row.get(0))
        .optional()
        .unwrap_or(None)
}

fn event_rows(path: &Path) -> BTreeMap<i64, String> {
    let connection = reader(path);
    let mut statement = connection
        .prepare("SELECT seq, event_json FROM events")
        .unwrap();
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn assert_kept(before: &BTreeMap<i64, String>, path: &Path, context: &str) {
    let after = event_rows(path);
    for (seq, json) in before {
        assert_eq!(after.get(seq), Some(json), "{context}: event {seq} lost");
    }
}

#[derive(Clone, PartialEq)]
enum Damage {
    None,
    DropDigest,
    DropChainGaps,
    Unreadable,
}

#[derive(Default)]
struct WriterReach {
    floor: bool,
    unfinished: bool,
    newer: bool,
    wal_refused: bool,
    wal_without_shm_refused: bool,
    wal_opened: bool,
    opened: bool,
}

fn write_history(rng: &mut SplitMix64, work: &Path) -> (String, Option<String>, Damage) {
    let (written, built) = if rng.below(2) == 0 {
        let version = rng.pick(&[&PRE_FLOOR_FIXTURES[..], &FIXTURES[..]].concat());
        fs::copy(fixture(version), work).unwrap();
        (version.to_string(), false)
    } else {
        let version = rng.pick(&[
            "0.52.9".into(),
            "0.53.0".into(),
            CURRENT.into(),
            next_version(),
        ]);
        let mut store = open_as(work, &version, &NoFaults).unwrap();
        for index in 0..=rng.below(3) {
            register(&mut store, &format!("w{index}"));
        }
        (version, true)
    };
    let pre_floor = release(&written).unwrap() < MIN_COMPATIBLE_STORE;
    let marker = if pre_floor && !built {
        None
    } else {
        rng.pick(&[
            None,
            Some("0.52.9".into()),
            Some("0.53.0".into()),
            Some(CURRENT.into()),
            Some(next_version()),
            Some(next_version()),
        ])
    };
    let damage = rng.pick(&[
        Damage::None,
        Damage::DropDigest,
        Damage::DropChainGaps,
        Damage::Unreadable,
        Damage::Unreadable,
    ]);
    (written, marker, damage)
}

fn last_write(connection: &Connection, marker: &Option<String>, damage: &Damage) {
    if let Some(marker) = marker {
        connection
            .execute("UPDATE newest_writer SET version = ?1", [marker])
            .unwrap();
    }
    match damage {
        Damage::None => {}
        Damage::DropDigest => connection
            .execute_batch("ALTER TABLE events DROP COLUMN digest")
            .unwrap(),
        Damage::DropChainGaps => connection.execute_batch("DROP TABLE chain_gaps").unwrap(),
        Damage::Unreadable => {
            connection
                .execute(
                    "INSERT INTO events (event_json, recorded_at_ms) VALUES (?1, 0)",
                    [r#"{"type":"a_kind_from_a_newer_build"}"#],
                )
                .unwrap();
        }
    }
}

fn run_writer_seed(seed: u64, reach: &mut WriterReach) {
    let mut rng = SplitMix64(seed);
    let directory = TempDir::new("writer", seed);
    let work = directory.0.join("work.sqlite3");
    let path = directory.0.join("state.sqlite3");
    let (written, marker, damage) = write_history(&mut rng, &work);
    let wal_only = (marker.is_some() || damage != Damage::None) && rng.below(2) == 0;
    let without_shm = wal_only && rng.below(2) == 0;
    {
        let connection = Connection::open(&work).unwrap();
        let mode: String = connection
            .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
            .unwrap();
        assert!(mode.eq_ignore_ascii_case("wal"), "seed {seed}");
        if wal_only {
            connection
                .execute_batch("PRAGMA wal_autocheckpoint = 0")
                .unwrap();
        }
        last_write(&connection, &marker, &damage);
        if wal_only {
            let copied: &[&str] = if without_shm {
                &["", "-wal"]
            } else {
                &["", "-wal", "-shm"]
            };
            for suffix in copied {
                fs::copy(sidecar(&work, suffix), sidecar(&path, suffix)).unwrap();
            }
        }
    }
    if !wal_only {
        fs::copy(&work, &path).unwrap();
    }
    let events = event_rows(&work);
    let recorded = marker.unwrap_or(written);
    let context =
        format!("seed {seed}: writer {recorded}, wal_only {wal_only}, without_shm {without_shm}");
    let bytes = file_bytes(&path);
    let result = Store::open(&path);
    let release_of = |version: &str| release(version).unwrap();
    let refusal = if release_of(&recorded) < MIN_COMPATIBLE_STORE {
        reach.floor = true;
        Some(format!("last written by LangSpan {recorded};"))
    } else if matches!(damage, Damage::DropDigest | Damage::DropChainGaps) {
        reach.unfinished = true;
        Some(format!(
            "last written by LangSpan {recorded} (upgrade to 0.53 did not finish)"
        ))
    } else {
        None
    };
    if let Some(expected) = refusal {
        let error = result.err().unwrap_or_else(|| panic!("{context}: opened"));
        let error = error.to_string();
        assert!(error.contains(&expected), "{context}: {error}");
        assert!(error.contains("LangSpan >= 0.53.0"), "{context}: {error}");
        let [main, wal, shm] = file_bytes(&path);
        assert!(main == bytes[0], "{context}: refusal changed the main file");
        assert!(
            wal == bytes[1],
            "{context}: refusal changed or created -wal"
        );
        if bytes[1].is_none() || bytes[2].is_some() {
            assert_eq!(shm.is_some(), bytes[2].is_some(), "{context}: -shm");
        }
        reach.wal_refused |= wal_only;
        reach.wal_without_shm_refused |= without_shm;
        return;
    }
    if damage == Damage::Unreadable {
        let error = result
            .err()
            .unwrap_or_else(|| panic!("{context}: opened"))
            .to_string();
        if release_of(&recorded) > release_of(CURRENT) {
            reach.newer = true;
            for part in [
                format!(
                    "last written by LangSpan {recorded} and holds records this build ({CURRENT}) cannot read"
                ),
                format!("start LangSpan {recorded} or later"),
            ] {
                assert!(error.contains(&part), "{context}: {error}");
            }
        } else {
            assert!(!error.contains("start LangSpan"), "{context}: {error}");
        }
        assert_eq!(
            newest_writer(&path).as_deref(),
            Some(recorded.as_str()),
            "{context}"
        );
        assert_eq!(
            event_rows(&path),
            events,
            "{context}: refusal changed events"
        );
        return;
    }
    let store = result.unwrap_or_else(|error| panic!("{context}: {error}"));
    assert!(!store.state().workspaces().is_empty(), "{context}");
    drop(store);
    let newest = release_of(&recorded).max(release_of(CURRENT));
    assert_eq!(
        newest_writer(&path).and_then(|version| release(&version)),
        Some(newest),
        "{context}"
    );
    assert_kept(&events, &path, &context);
    reach.opened = true;
    reach.wal_opened |= wal_only;
}

#[test]
fn the_store_refuses_a_pre_floor_or_unfinished_writer_without_writing() {
    let mut reach = WriterReach::default();
    crate::time::run_dst_seeds(SEEDS, |seed| run_writer_seed(seed, &mut reach));
    let WriterReach {
        floor,
        unfinished,
        newer,
        wal_refused,
        wal_without_shm_refused,
        wal_opened,
        opened,
    } = reach;
    assert!(floor, "no seed wrote a pre-floor store");
    assert!(unfinished, "no seed left an unfinished upgrade");
    assert!(newer, "no seed named a newer writer");
    assert!(
        wal_refused,
        "no seed refused a store with records only in -wal"
    );
    assert!(
        wal_without_shm_refused,
        "no seed refused a store with records only in -wal and no -shm"
    );
    assert!(
        wal_opened,
        "no seed opened a store with records only in -wal"
    );
    assert!(opened, "no seed opened a store");
}

struct Persisted {
    generation: u64,
    newest: Option<[u64; 3]>,
    events: BTreeMap<i64, String>,
}

fn persisted(path: &Path) -> Persisted {
    if !path.exists() {
        return Persisted {
            generation: 0,
            newest: None,
            events: BTreeMap::new(),
        };
    }
    let probe = path.with_file_name("probe.sqlite3");
    for suffix in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(sidecar(&probe, suffix));
    }
    fs::copy(path, &probe).unwrap();
    if sidecar(path, "-wal").exists() {
        fs::copy(sidecar(path, "-wal"), sidecar(&probe, "-wal")).unwrap();
    }
    let connection = reader(&probe);
    let version: i64 = connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    if version == 0 {
        return Persisted {
            generation: 0,
            newest: None,
            events: BTreeMap::new(),
        };
    }
    let (state, _) = Store::recover(&connection).unwrap();
    Persisted {
        generation: state.generation(),
        newest: newest_writer(&probe).and_then(|version| release(&version)),
        events: event_rows(&probe),
    }
}

#[derive(Default)]
struct CrashReach {
    points: Vec<FaultPoint>,
    reopened: bool,
    killed_with_wal_only_records: bool,
}

fn kill(root: &Path, path: &Path, step: u64, id: &str, reach: &mut CrashReach) -> PathBuf {
    let killed = root.join(format!("killed-{step}"));
    fs::create_dir(&killed).unwrap();
    let main_only = killed.join("main-only.sqlite3");
    fs::copy(path, &main_only).unwrap();
    let in_main: i64 = reader(&main_only)
        .query_row(
            "SELECT count(*) FROM events
             WHERE instr(event_json, 'workspace_registered') AND instr(event_json, ?1)",
            [format!("\"{id}\"")],
            |row| row.get(0),
        )
        .unwrap_or(0);
    reach.killed_with_wal_only_records |= in_main == 0;
    let copy = killed.join("state.sqlite3");
    fs::copy(path, &copy).unwrap();
    fs::copy(sidecar(path, "-wal"), sidecar(&copy, "-wal")).unwrap();
    copy
}

fn run_crash_seed(seed: u64, reach: &mut CrashReach) {
    let mut rng = SplitMix64(seed);
    let directory = TempDir::new("crash", seed);
    let mut path = directory.0.join("state.sqlite3");
    if rng.below(2) == 0 {
        fs::copy(fixture(rng.pick(&FIXTURES)), &path).unwrap();
    }
    let versions = [
        "0.53.0".into(),
        "0.54.0".into(),
        CURRENT.into(),
        next_version(),
    ];
    let mut registered: Vec<String> = Vec::new();
    let mut crashed = false;
    for step in 0..3 + rng.below(4) {
        let version: String = rng.pick(&versions);
        let fire = (rng.below(3) != 0).then(|| rng.pick(&POINTS));
        let context = format!("seed {seed} step {step}: build {version}, fault {fire:?}");
        let faults = SimFaults {
            fire,
            hit: Cell::new(false),
        };
        let before = persisted(&path);
        let result = open_as(&path, &version, &faults);
        let opened = result.is_ok();
        match result {
            Ok(mut store) => {
                assert!(!faults.hit.get(), "{context}");
                assert_eq!(
                    store.state().generation(),
                    before.generation + 1,
                    "{context}: generation"
                );
                for id in &registered {
                    assert!(
                        store.state().workspaces().contains_key(id.as_str()),
                        "{context}: {id} lost"
                    );
                }
                reach.reopened |= crashed;
                crashed = false;
                let id = format!("w{step}");
                register(&mut store, &id);
                if rng.below(2) == 0 {
                    path = kill(&directory.0, &path, step, &id, reach);
                }
                registered.push(id);
                drop(store);
            }
            Err(error) => {
                let message = error.to_string();
                assert!(
                    !message.contains("unversioned database contains tables"),
                    "{context}: {message}"
                );
                let Some(Injected(point)) = error.downcast_ref::<Injected>() else {
                    panic!("{context}: {message}");
                };
                assert!(faults.hit.get(), "{context}");
                if !reach.points.contains(point) {
                    reach.points.push(*point);
                }
                crashed = true;
            }
        }
        let after = persisted(&path);
        assert!(
            after.newest >= before.newest,
            "{context}: newest_writer lowered"
        );
        for (seq, json) in &before.events {
            assert_eq!(
                after.events.get(seq),
                Some(json),
                "{context}: event {seq} lost"
            );
        }
        assert_eq!(
            after.generation,
            before.generation + u64::from(opened),
            "{context}: generation"
        );
    }
    let store = open_as(&path, &next_version(), &NoFaults)
        .unwrap_or_else(|error| panic!("seed {seed}: final open: {error}"));
    for id in &registered {
        assert!(
            store.state().workspaces().contains_key(id.as_str()),
            "seed {seed}: {id} lost"
        );
    }
}

#[test]
fn a_crash_midway_through_store_init_never_loses_or_lowers_anything() {
    let mut reach = CrashReach::default();
    crate::time::run_dst_seeds(SEEDS, |seed| run_crash_seed(seed, &mut reach));
    for point in POINTS {
        assert!(
            reach.points.contains(&point),
            "no seed crashed at {point:?}"
        );
    }
    assert!(reach.reopened, "no seed reopened after a crash");
    assert!(
        reach.killed_with_wal_only_records,
        "no seed killed a store with records only in -wal"
    );
}
