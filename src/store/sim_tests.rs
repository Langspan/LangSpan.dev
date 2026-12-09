use super::faults::{FaultPoint, Faults, Injected, NoFaults, StoreEnv};
use super::*;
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

fn newest_writer(path: &Path) -> Option<String> {
    let connection = chain::read_only(path).unwrap();
    connection
        .query_row("SELECT version FROM newest_writer", [], |row| row.get(0))
        .optional()
        .unwrap_or(None)
}

fn event_rows(path: &Path) -> BTreeMap<i64, String> {
    let connection = chain::read_only(path).unwrap();
    let mut statement = connection
        .prepare("SELECT seq, event_json FROM events")
        .unwrap();
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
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
    let connection = chain::read_only(path).unwrap();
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
        newest: newest_writer(path).and_then(|version| release(&version)),
        events: event_rows(path),
    }
}

#[derive(Default)]
struct CrashReach {
    points: Vec<FaultPoint>,
    reopened: bool,
    killed: bool,
}

fn run_crash_seed(seed: u64, reach: &mut CrashReach) {
    let mut rng = SplitMix64(seed);
    let directory = TempDir::new("crash", seed);
    let path = directory.0.join("state.sqlite3");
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
                registered.push(id);
                if rng.below(2) == 0 {
                    std::mem::forget(store);
                    reach.killed = true;
                }
            }
            Err(error) => {
                let message = error.to_string();
                assert!(
                    !message.contains("unversioned database contains tables"),
                    "{context}: {message}"
                );
                if let Some(Injected(point)) = error.downcast_ref::<Injected>() {
                    assert!(faults.hit.get(), "{context}");
                    if !reach.points.contains(point) {
                        reach.points.push(*point);
                    }
                    crashed = true;
                } else {
                    assert!(
                        message.contains("last written by LangSpan"),
                        "{context}: {message}"
                    );
                }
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
    for seed in 0..SEEDS {
        run_crash_seed(seed, &mut reach);
    }
    for point in POINTS {
        assert!(
            reach.points.contains(&point),
            "no seed crashed at {point:?}"
        );
    }
    assert!(reach.reopened, "no seed reopened after a crash");
    assert!(reach.killed, "no seed killed an open store");
}
