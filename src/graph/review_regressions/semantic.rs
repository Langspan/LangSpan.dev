use super::*;

fn far() -> Instant {
    Instant::now() + Duration::from_secs(60)
}

#[test]
fn an_index_is_built_from_its_first_committed_pass() {
    let (dir, mut db) = setup("semantic-built");
    let reg = of(&dir.0);
    let path = dir.0.join("graph.sqlite3");
    db.connection
        .execute_batch(
            "CREATE TEMP TRIGGER fails BEFORE INSERT ON main.symbols
             BEGIN SELECT RAISE(ABORT, 'on purpose'); END;",
        )
        .unwrap();
    let api = ("src/api.rs", "pub struct Clock;");
    fs::create_dir_all(dir.0.join("src")).unwrap();
    fs::write(dir.0.join(api.0), api.1).unwrap();
    assert!(
        db.update("w", &dir.0, 0, &scan_of(&[api]), NOW, far())
            .is_err()
    );
    assert!(!db.built_for(&reg).unwrap());
    db.connection.execute_batch("DROP TRIGGER fails").unwrap();
    pass(&dir, &mut db, &[api]);
    assert!(db.built_for(&reg).unwrap());
    db.connection
        .execute("DELETE FROM retries WHERE stage = 'built'", [])
        .unwrap();
    drop(db);
    let db = Index::open(&path).unwrap();
    assert!(db.built_for(&reg).unwrap(), "an index from an older build");
}

#[test]
fn a_question_past_its_deadline_is_an_error_not_an_answer() {
    let (dir, mut db) = setup("semantic-deadline");
    let api = ("src/api.ts", "export function run() {}");
    let caller = ("src/use.ts", "import * as api from './api';\napi.run();");
    pass(&dir, &mut db, &[api, caller]);
    let reg = of(&dir.0);
    let ask = |deadline| db.direct_use(&reg, api.0, "run", caller.0, deadline);
    assert!(ask(far()).unwrap());
    assert!(ask(Instant::now()).is_err());
}

#[test]
fn semantic_top_level_value_use_is_distinct_from_the_import_declaration() {
    let (dir, mut db) = setup("semantic-top-level");
    let api = ("api.ts", "export const size = 2;");
    let user = ("user.ts", "import { size } from './api';\nsize + 1;");
    let unused = ("unused.ts", "import {\n size\n} from './api';\n42;");
    pass(&dir, &mut db, &[api, user, unused]);
    let reg = of(&dir.0);
    assert!(db.direct_use(&reg, api.0, "size", user.0, far()).unwrap());
    assert!(!db.direct_use(&reg, api.0, "size", unused.0, far()).unwrap());
}

#[test]
fn only_locally_parsed_public_visibility_survives_reopening() {
    let (dir, mut writer) = setup("semantic-visibility");
    let api = ("src/api.rs", "pub struct Clock;\npub(crate) struct Local;");
    pass(&dir, &mut writer, &[api]);
    let exported = transfer(&writer, &dir.0);
    let reg = of(&dir.0);
    let scan = scan_of(&[api]);
    let digest = &scan.files[api.0];
    let native = dir.0.join("graph.sqlite3");
    let imported = dir.0.join("imported.sqlite3");
    let mut destination = Index::open(&imported).unwrap();
    destination
        .import(
            &reg,
            &scan,
            &mut &exported[..],
            true,
            NOW,
            Instant::now() + Duration::from_secs(5),
        )
        .unwrap();
    drop(destination);
    for (path, expected) in [(&native, true), (&imported, false)] {
        let db = Index::open_reader(path).unwrap();
        assert!(db.built_for(&reg).unwrap());
        for base in [Some(digest.as_str()), None] {
            let public = |name| db.public_symbol(&reg, api.0, name, base).unwrap();
            assert_eq!(public("Clock"), expected);
            assert!(!public("Local"));
        }
        assert!(
            !db.public_symbol(&reg, api.0, "Clock", Some("other"))
                .unwrap()
        );
    }
    writer
        .connection
        .execute("UPDATE symbols SET public = NULL", [])
        .unwrap();
    drop(writer);
    let legacy = Index::open_reader(&native).unwrap();
    assert!(legacy.built_for(&reg).unwrap());
    assert!(
        !legacy
            .public_symbol(&reg, api.0, "Clock", Some(digest))
            .unwrap()
    );
}

#[test]
fn semantic_root_item_and_top_level_type_reference_survive_restart() {
    let (dir, mut db) = setup("semantic-root-type");
    let root = ("src/lib.rs", "pub struct Clock;");
    let consumer = (
        "src/use.rs",
        "use crate::Clock;\nconst _: Option<Clock> = None;",
    );
    pass(&dir, &mut db, &[root, consumer]);
    drop(db);
    let db = Index::open_reader(&dir.0.join("graph.sqlite3")).unwrap();
    let reg = of(&dir.0);
    assert!(
        db.direct_use(&reg, root.0, "Clock", consumer.0, far())
            .unwrap()
    );
}

#[test]
fn hydrated_semantic_uses_require_the_module_and_symbol_in_this_registration() {
    let (dir, mut writer) = setup("semantic-uses");
    let reg = of(&dir.0);
    assert!(!writer.built_for(&reg).unwrap());
    let files = [
        ("src/api.ts", "export function save() {}"),
        ("src/other.ts", "export function save() {}"),
        ("src/uses.ts", "import * as api from './api';\napi.save();"),
        (
            "src/unresolved.ts",
            "import * as api from 'api';\napi.save();",
        ),
        ("src/import_only.ts", "import * as api from './api';"),
        ("src/indirect.ts", "import * as u from './uses';\nu.save();"),
    ];
    pass(&dir, &mut writer, &files);
    drop(writer);
    let db = Index::open_reader(&dir.0.join("graph.sqlite3")).unwrap();
    assert!(db.built_for(&reg).unwrap());
    let rebound = crate::ids::registration::Registration {
        revision: 1,
        ..reg.clone()
    };
    assert!(!db.built_for(&rebound).unwrap());
    assert!(
        !db.direct_use(&rebound, "src/api.ts", "save", "src/uses.ts", far())
            .unwrap()
    );
    assert!(
        db.direct_use(&reg, "src/api.ts", "save", "src/uses.ts", far())
            .unwrap()
    );
    for path in ["src/indirect.ts", "src/import_only.ts", "src/unresolved.ts"] {
        assert!(
            !db.direct_use(&reg, "src/api.ts", "save", path, far())
                .unwrap(),
            "{path}"
        );
    }
    assert!(
        !db.direct_use(&reg, "src/other.ts", "save", "src/uses.ts", far())
            .unwrap()
    );
    assert!(
        !db.direct_use(&reg, "src/api.ts", "absent", "src/uses.ts", far())
            .unwrap()
    );
}

#[test]
fn semantic_refresh_replaces_changed_uses_and_resolves_unchanged_importers_again() {
    let (dir, mut db) = setup("semantic-refresh");
    let registration = of(&dir.0);
    let caller = ("src/use.ts", "import * as api from './api';\napi.save();");
    let fallback = ("src/api/index.ts", "export function save() {}");
    let preferred = ("src/api.ts", fallback.1);
    pass(&dir, &mut db, &[caller, fallback]);
    let uses = |db: &Index, module: &str, name: &str| {
        db.direct_use(&registration, module, name, caller.0, far())
            .unwrap()
    };
    assert!(uses(&db, fallback.0, "save"));
    pass(&dir, &mut db, &[caller, fallback, preferred]);
    assert!(!uses(&db, fallback.0, "save"));
    assert!(uses(&db, preferred.0, "save"));
    pass(
        &dir,
        &mut db,
        &[
            (caller.0, "import * as api from './api';\napi.load();"),
            preferred,
        ],
    );
    assert!(!uses(&db, preferred.0, "save"));
    assert!(uses(&db, preferred.0, "load"));
}

#[test]
fn semantic_lookup_requires_a_current_version_and_a_resolved_rust_module() {
    let (dir, mut db) = setup("semantic-rust");
    let reg = of(&dir.0);
    let api = ("src/api.rs", "pub struct Clock;");
    let root = ("src/lib.rs", "mod api; pub struct Clock;");
    let file = ("src/a.rs", "use crate::api::Clock;\nfn f(_: Clock) {}");
    let missing = ("src/b.rs", "use crate::missing::Clock;\nfn f(_: Clock) {}");
    let unused = ("src/c.rs", "use crate::api::{\nClock\n};\nfn f() {}");
    pass(&dir, &mut db, &[api, root, file, missing, unused]);
    assert!(db.direct_use(&reg, api.0, "Clock", file.0, far()).unwrap());
    assert!(
        !db.direct_use(&reg, root.0, "Clock", missing.0, far())
            .unwrap()
    );
    assert!(
        !db.direct_use(&reg, api.0, "Clock", unused.0, far())
            .unwrap()
    );
    let late = (file.0, "fn unrelated() {}");
    db.set_files_per_pass(0);
    pass(&dir, &mut db, &[api, root, late]);
    assert!(db.direct_use(&reg, api.0, "Clock", file.0, far()).unwrap());
    db.set_files_per_pass(FILES_PER_PASS);
    fs::write(dir.0.join(file.0), "changed after the scan").unwrap();
    db.update("w", &dir.0, 0, &scan_of(&[api, root, late]), NOW, far())
        .unwrap();
    assert!(!db.direct_use(&reg, api.0, "Clock", file.0, far()).unwrap());
}

#[test]
fn an_unresolved_crate_item_is_not_evidence_for_an_unrelated_root_symbol() {
    let (dir, mut db) = setup("semantic-root");
    let root = ("src/lib.rs", "pub struct Clock;");
    let file = ("src/a.rs", "use crate::Missing;\nfn f(_: Clock) {}");
    pass(&dir, &mut db, &[root, file]);
    let reg = of(&dir.0);
    assert!(!db.direct_use(&reg, root.0, "Clock", file.0, far()).unwrap());
}

#[test]
#[ignore = "measure the direct-use lookup"]
fn semantic_lookup_latency() {
    let (dir, mut db) = setup("semantic-latency");
    let paths: Vec<_> = (0..128).map(|n| format!("src/caller{n}.ts")).collect();
    let source = "import * as api from './api';\napi.save();";
    let api = "src/api.ts";
    let files: Vec<_> = paths
        .iter()
        .map(|p| (p.as_str(), source))
        .chain([(api, "export function save() {}")])
        .collect();
    pass(&dir, &mut db, &files);
    let reg = of(&dir.0);
    let deadline = far();
    let mut samples = Vec::with_capacity(32768);
    for i in 0..32768 {
        let symbol = if i % 2 == 0 { "save" } else { "absent" };
        let path = &paths[(i / 2) % paths.len()];
        let start = Instant::now();
        let found = std::hint::black_box(&db)
            .direct_use(&reg, api, symbol, path, deadline)
            .unwrap();
        samples.push(start.elapsed());
        assert_eq!(found, i % 2 == 0);
    }
    samples.sort_unstable();
    let p99 = samples[samples.len() * 99 / 100];
    println!(
        "{} lookups, p50 {:?}, p99 {p99:?}, max {:?}",
        samples.len(),
        samples[samples.len() / 2],
        samples.last().unwrap()
    );
    assert!(p99 <= Duration::from_millis(1), "{p99:?}");
}
