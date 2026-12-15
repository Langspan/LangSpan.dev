use super::*;

#[test]
fn semantic_top_level_value_use_is_distinct_from_the_import_declaration() {
    let (dir, mut db) = setup("semantic-top-level");
    let api = ("api.ts", "export const size = 2;");
    let user = ("user.ts", "import { size } from './api';\nsize + 1;");
    let unused = ("unused.ts", "import {\n size\n} from './api';\n42;");
    pass(&dir, &mut db, &[api, user, unused]);
    let facts = db.semantic_index(&of(&dir.0)).unwrap().unwrap();
    assert!(facts.direct_use(api.0, "size", user.0));
    assert!(!facts.direct_use(api.0, "size", unused.0));
}

#[test]
fn semantic_evidence_over_budget_is_omitted_until_capacity_returns() {
    let (dir, mut db) = setup("semantic-budget");
    let api = ("src/api.ts", "export function run() {}");
    let caller = ("src/use.ts", "import * as api from './api';\napi.run();");
    pass(&dir, &mut db, &[api, caller]);
    let reg = of(&dir.0);
    let mut snapshot = None;
    db.refresh_budgeted(&reg, &mut snapshot, 0).unwrap();
    assert!(
        !snapshot
            .as_ref()
            .unwrap()
            .direct_use(api.0, "run", caller.0)
    );
    db.refresh_budgeted(&reg, &mut snapshot, 4096).unwrap();
    assert!(snapshot.unwrap().direct_use(api.0, "run", caller.0));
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
        let mut db = Index::open_reader(path).unwrap();
        let facts = db.semantic_index(&reg).unwrap().unwrap();
        assert_eq!(facts.public_symbol(api.0, "Clock", digest), expected);
        let admission: &dyn crate::store::SemanticFacts = &facts;
        assert_eq!(admission.public_symbol(api.0, "Clock", None), expected);
        assert!(!facts.public_symbol(api.0, "Local", digest));
    }
    writer
        .connection
        .execute("UPDATE symbols SET public = NULL", [])
        .unwrap();
    drop(writer);
    let mut legacy = Index::open_reader(&native).unwrap();
    assert!(
        !legacy
            .semantic_index(&reg)
            .unwrap()
            .unwrap()
            .public_symbol(api.0, "Clock", digest)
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
    let mut db = Index::open_reader(&dir.0.join("graph.sqlite3")).unwrap();
    let facts = db.semantic_index(&of(&dir.0)).unwrap().unwrap();
    assert!(facts.direct_use(root.0, "Clock", consumer.0));
}

#[test]
fn hydrated_semantic_uses_require_the_module_and_symbol_in_this_registration() {
    let (dir, mut writer) = setup("semantic-uses");
    let of = of(&dir.0);
    assert!(writer.semantic_index(&of).unwrap().is_none());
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
    let mut reader = Index::open_reader(&dir.0.join("graph.sqlite3")).unwrap();
    let facts = reader.semantic_index(&of).unwrap().unwrap();
    let rebound = crate::ids::registration::Registration {
        revision: 1,
        ..of.clone()
    };
    assert!(reader.semantic_index(&rebound).unwrap().is_none());
    drop(reader);
    assert!(facts.direct_use("src/api.ts", "save", "src/uses.ts"));
    for path in ["src/indirect.ts", "src/import_only.ts", "src/unresolved.ts"] {
        assert!(!facts.direct_use("src/api.ts", "save", path), "{path}");
    }
    assert!(!facts.direct_use("src/other.ts", "save", "src/uses.ts"));
    assert!(!facts.direct_use("src/api.ts", "absent", "src/uses.ts"));
}

#[test]
fn semantic_refresh_replaces_changed_uses_and_resolves_unchanged_importers_again() {
    let (dir, mut db) = setup("semantic-refresh");
    let registration = of(&dir.0);
    let caller = ("src/use.ts", "import * as api from './api';\napi.save();");
    let fallback = ("src/api/index.ts", "export function save() {}");
    let preferred = ("src/api.ts", fallback.1);
    pass(&dir, &mut db, &[caller, fallback]);
    let mut facts = db.semantic_index(&registration).unwrap();
    assert!(
        facts
            .as_ref()
            .unwrap()
            .direct_use(fallback.0, "save", caller.0)
    );
    pass(&dir, &mut db, &[caller, fallback, preferred]);
    db.refresh_semantic_index(&registration, &mut facts)
        .unwrap();
    let updated = facts.as_ref().unwrap();
    assert!(!updated.direct_use(fallback.0, "save", caller.0));
    assert!(updated.direct_use(preferred.0, "save", caller.0));
    pass(
        &dir,
        &mut db,
        &[
            (caller.0, "import * as api from './api';\napi.load();"),
            preferred,
        ],
    );
    db.refresh_semantic_index(&registration, &mut facts)
        .unwrap();
    let updated = facts.as_ref().unwrap();
    assert!(!updated.direct_use(preferred.0, "save", caller.0));
    assert!(updated.direct_use(preferred.0, "load", caller.0));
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
    let mut index = db.semantic_index(&reg).unwrap();
    let facts = index.as_ref().unwrap();
    assert!(facts.direct_use(api.0, "Clock", file.0));
    assert!(!facts.direct_use(root.0, "Clock", missing.0));
    assert!(!facts.direct_use(api.0, "Clock", unused.0));
    db.set_files_per_pass(0);
    pass(&dir, &mut db, &[api, root, (file.0, "fn unrelated() {}")]);
    db.refresh_semantic_index(&reg, &mut index).unwrap();
    assert!(!index.unwrap().direct_use(api.0, "Clock", file.0));
}

#[test]
fn an_unresolved_crate_item_is_not_evidence_for_an_unrelated_root_symbol() {
    let (dir, mut db) = setup("semantic-root");
    let root = ("src/lib.rs", "pub struct Clock;");
    let file = ("src/a.rs", "use crate::Missing;\nfn f(_: Clock) {}");
    pass(&dir, &mut db, &[root, file]);
    let facts = db.semantic_index(&of(&dir.0)).unwrap().unwrap();
    assert!(!facts.direct_use(root.0, "Clock", file.0));
}

#[test]
#[ignore = "measure the in-memory direct-use lookup"]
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
    let facts = db.semantic_index(&of(&dir.0)).unwrap().unwrap();
    drop(db);
    let mut samples = Vec::with_capacity(32768);
    for i in 0..32768 {
        let symbol = if i % 2 == 0 { "save" } else { "absent" };
        let path = &paths[(i / 2) % paths.len()];
        let start = Instant::now();
        let found = std::hint::black_box(&facts).direct_use(api, symbol, path);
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
