use super::*;

#[test]
fn hydrated_semantic_uses_require_the_module_and_symbol_in_this_registration() {
    let (dir, mut writer) = setup("semantic-uses");
    let of = of(&dir.0);
    assert!(writer.semantic_index(&of).unwrap().is_none());
    let files = [
        ("src/api.ts", "export function save() {}"),
        ("src/other.ts", "export function save() {}"),
        ("src/uses.ts", "import * as api from './api';\napi.save();"),
        ("src/unresolved.ts", "import * as api from 'api';\napi.save();"),
        ("src/import_only.ts", "import * as api from './api';"),
        ("src/indirect.ts", "import * as u from './uses';\nu.save();"),
    ];
    pass(&dir, &mut writer, &files);
    drop(writer);
    let mut reader = Index::open_reader(&dir.0.join("graph.sqlite3")).unwrap();
    let facts = reader.semantic_index(&of).unwrap().unwrap();
    let rebound = crate::ids::registration::Registration { revision: 1, ..of.clone() };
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
    assert!(facts.as_ref().unwrap().direct_use(fallback.0, "save", caller.0));
    pass(&dir, &mut db, &[caller, fallback, preferred]);
    db.refresh_semantic_index(&registration, &mut facts).unwrap();
    let updated = facts.as_ref().unwrap();
    assert!(!updated.direct_use(fallback.0, "save", caller.0));
    assert!(updated.direct_use(preferred.0, "save", caller.0));
    pass(&dir, &mut db, &[(caller.0, "import * as api from './api';\napi.load();"), preferred]);
    db.refresh_semantic_index(&registration, &mut facts).unwrap();
    let updated = facts.as_ref().unwrap();
    assert!(!updated.direct_use(preferred.0, "save", caller.0));
    assert!(updated.direct_use(preferred.0, "load", caller.0));
}
