use std::path::{Path, PathBuf};

/// The golden stores of ADR 0015, `tests/fixtures/store-<release>/`: each
/// with the release that wrote it, in name order.
pub fn golden_stores() -> Vec<(String, PathBuf)> {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut stores = Vec::new();
    for entry in std::fs::read_dir(fixtures).unwrap() {
        let directory = entry.unwrap().path();
        let name = directory.file_name().unwrap().to_str().unwrap();
        let Some(release) = name.strip_prefix("store-") else {
            continue;
        };
        let before = stores.len();
        for file in std::fs::read_dir(&directory).unwrap() {
            let store = file.unwrap().path();
            if store.extension().is_some_and(|kind| kind == "sqlite3") {
                stores.push((release.to_owned(), store));
            }
        }
        assert!(stores.len() > before, "{name} holds no store");
    }
    assert!(!stores.is_empty(), "there is no golden store");
    stores.sort();
    stores
}
