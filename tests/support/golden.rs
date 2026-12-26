use std::path::{Path, PathBuf};

pub const UPDATE: &str = "LANGSPAN_UPDATE_GOLDEN";

fn path_of(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(name)
}

pub fn check(name: &str, actual: &str) {
    let path = path_of(name);
    if std::env::var_os(UPDATE).is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path).ok();
    if expected.as_deref() == Some(actual) {
        return;
    }
    let expected = expected.unwrap_or_default();
    let written = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/golden-actual")
        .join(name);
    std::fs::create_dir_all(written.parent().unwrap()).unwrap();
    std::fs::write(&written, actual).unwrap();
    let mut expected_lines = expected.split_inclusive('\n');
    let mut actual_lines = actual.split_inclusive('\n');
    let mut line = 1;
    loop {
        match (expected_lines.next(), actual_lines.next()) {
            (Some(left), Some(right)) if left == right => line += 1,
            (left, right) => panic!(
                "output differs from tests/golden/{name} (missing or empty if it is new) at line {line}:\n  golden: {left:?}\n  now:    {right:?}\nThe whole output is in target/golden-actual/{name}. If the change is intended, run this test with {UPDATE}=1 and review `git diff tests/golden`."
            ),
        }
    }
}
