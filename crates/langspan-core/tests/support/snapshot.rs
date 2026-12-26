use langspan_core::{SnapshotRecord, State};
use serde_json::{Value, json};
use std::path::Path;

pub const UPDATE: &str = "LANGSPAN_UPDATE_GOLDEN";

const SHOWN: usize = 40;

pub fn state_json(state: &State) -> String {
    let value = serde_json::to_value(SnapshotRecord::of(state)).expect("a state serializes");
    serde_json::to_string_pretty(&sorted(value)).expect("a state serializes") + "\n"
}

fn sorted(value: Value) -> Value {
    match value {
        Value::Object(fields) => {
            let mut fields: Vec<(String, Value)> = fields.into_iter().collect();
            fields.sort_by(|(a, _), (b, _)| a.cmp(b));
            Value::Object(fields.into_iter().map(|(k, v)| (k, sorted(v))).collect())
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sorted).collect()),
        other => other,
    }
}

pub fn check(path: &Path, actual: &str) {
    if let Some(difference) = differs(path, actual) {
        panic!("{difference}");
    }
}

pub fn differs(path: &Path, actual: &str) -> Option<String> {
    let relative = path
        .strip_prefix(env!("CARGO_MANIFEST_DIR"))
        .expect("a snapshot is in its crate");
    let name = relative.display();
    if std::env::var_os(UPDATE).is_some() {
        std::fs::write(path, actual).unwrap_or_else(|e| panic!("cannot write {name}: {e}"));
        return None;
    }
    let expected = std::fs::read_to_string(path).unwrap_or_default();
    if expected == actual {
        return None;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .find(|dir| dir.join("Cargo.lock").is_file())
        .expect("the workspace root holds Cargo.lock");
    let written = root.join("target/golden-actual").join(relative);
    let saved = std::fs::create_dir_all(written.parent().expect("a parent"))
        .and_then(|()| std::fs::write(&written, actual))
        .map_or_else(
            |e| format!("could not be written to target/golden-actual: {e}"),
            |()| format!("is in target/golden-actual/{name}"),
        );
    Some(format!(
        "{name} differs from the replay (`-` committed, `+` now):\n{}\nThe whole replay {saved}. If the change is intended, run this test with {UPDATE}=1, review `git diff`, and explain the change in the pull request.",
        difference(&expected, actual)
    ))
}

fn difference(expected: &str, actual: &str) -> String {
    let old: Vec<&str> = expected.lines().collect();
    let new: Vec<&str> = actual.lines().collect();
    let start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let end = old[start..]
        .iter()
        .rev()
        .zip(new[start..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let mut shown = vec![format!("@@ line {} @@", start + 1)];
    shown.extend(old[start..old.len() - end].iter().map(|l| format!("-{l}")));
    shown.extend(new[start..new.len() - end].iter().map(|l| format!("+{l}")));
    if shown.len() > SHOWN + 1 {
        let more = shown.len() - SHOWN - 1;
        shown.truncate(SHOWN + 1);
        shown.push(format!("... {more} more lines"));
    }
    shown.join("\n")
}

#[test]
fn a_snapshot_sorts_keys_whatever_the_serde_json_features() {
    let mut inner = serde_json::Map::new();
    inner.insert("b".into(), json!(1));
    inner.insert("a".into(), json!([{"d": 1, "c": 2}]));
    let mut outer = serde_json::Map::new();
    outer.insert("z".into(), Value::Object(inner));
    outer.insert("y".into(), json!(0));
    assert_eq!(
        serde_json::to_string(&sorted(Value::Object(outer))).expect("a value serializes"),
        r#"{"y":0,"z":{"a":[{"c":2,"d":1}],"b":1}}"#
    );
}
