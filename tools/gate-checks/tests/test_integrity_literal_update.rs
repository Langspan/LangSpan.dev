#![cfg(unix)]

mod ti_support;

use serde_json::Value;
use ti_support::{CLEAN, Files, assert_flagged, run_diff};

const CARGO: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\n";
const OLD_LIB: &str =
    "pub fn line(n: u32) -> String {\n    format!(\"langspan · {n} sessions here\")\n}\n";
const NEW_LIB: &str = "pub fn line(n: u32) -> String {\n    let conflicts = match n {\n        0 => String::new(),\n        1 => \" · 1 conflict prevented\".into(),\n        c => format!(\" · {c} conflicts prevented\"),\n    };\n    format!(\"◆ langspan  {n} working · all clear{conflicts} · checks ✓\")\n}\n";
const OLD_TEST: &str = "#[test]\nfn line_counts() {\n    assert_eq!(app::line(0), \"langspan · 0 sessions here\");\n    assert_eq!(\n        app::line(3),\n        \"langspan · 3 sessions here\"\n    );\n    assert!(app::line(1).contains(\"1 sessions here\"), \"{}\", app::line(1));\n}\n";
const NEW_TEST: &str = "#[test]\nfn line_counts() {\n    assert_eq!(app::line(0), \"◆ langspan  0 working · all clear · checks ✓\");\n    assert_eq!(\n        app::line(3),\n        \"◆ langspan  3 working · all clear · 3 conflicts prevented · checks ✓\"\n    );\n    assert!(app::line(1).contains(\"1 conflict prevented\"), \"{}\", app::line(1));\n}\n";
const KEEP: &str = "#[test]\nfn keeps() {\n    assert!(app::line(2).len() > 3);\n}\n";

fn base() -> Files {
    files! {
        "Cargo.toml" => CARGO,
        "src/lib.rs" => OLD_LIB,
        "tests/status.rs" => format!("{OLD_TEST}\n{KEEP}"),
    }
}

fn head_with(test: &str) -> Files {
    files! {
        "Cargo.toml" => CARGO,
        "src/lib.rs" => NEW_LIB,
        "tests/status.rs" => format!("{test}\n{KEEP}"),
    }
}

fn kinds(data: &Value, key: &str) -> Vec<(String, String)> {
    data[key]
        .as_array()
        .map(|items| {
            items
                .iter()
                .map(|item| {
                    (
                        item["kind"].as_str().expect("a kind").to_string(),
                        item["path"].as_str().expect("a path").to_string(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

fn removed(n: usize) -> Vec<(String, String)> {
    vec![
        (
            "removed_assertion".to_string(),
            "tests/status.rs".to_string()
        );
        n
    ]
}

#[test]
fn expectations_that_track_a_changed_production_string_are_cleared() {
    let diff = run_diff(&base(), &head_with(NEW_TEST), true);
    assert_eq!(diff.run.code, Some(0), "{}", diff.run.all());
    assert!(diff.run.stdout.contains(CLEAN), "{}", diff.run.all());
    assert!(
        diff.run
            .stdout
            .contains("cleared expectation literal update: tests/status.rs"),
        "{}",
        diff.run.all()
    );
    let data = diff.data.expect("a report");
    assert_eq!(kinds(&data, "findings"), vec![]);
    assert_eq!(kinds(&data, "cleared"), removed(3));
}

#[test]
fn a_literal_changed_with_no_production_change_is_still_flagged() {
    let mut head = head_with(NEW_TEST);
    head.insert("src/lib.rs".into(), OLD_LIB.into());
    let diff = run_diff(&base(), &head, true);
    assert_eq!(diff.run.code, Some(1), "{}", diff.run.all());
    assert!(
        diff.run.stdout.contains(
            "removed assertion in tests/status.rs: assert_eq!(app::line(0), \"langspan · 0 sessions here\");"
        ),
        "{}",
        diff.run.all()
    );
    assert_eq!(kinds(&diff.data.expect("a report"), "findings"), removed(3));
}

#[test]
fn a_literal_whose_old_value_production_still_prints_is_still_flagged() {
    let mut head = head_with(NEW_TEST);
    head.insert(
        "src/lib.rs".into(),
        format!("{NEW_LIB}pub const OLD: &str = \"langspan · 0 sessions here\";\n"),
    );
    let data = run_diff(&base(), &head, true).data.expect("a report");
    assert_eq!(kinds(&data, "findings"), removed(1));
    assert_eq!(kinds(&data, "cleared"), removed(2));
}

#[test]
fn assert_eq_changed_to_assert_is_still_flagged() {
    let test = NEW_TEST.replace(
        "assert_eq!(app::line(0), \"◆ langspan  0 working · all clear · checks ✓\");",
        "assert!(app::line(0) != \"◆ langspan  0 working · all clear · checks ✓\");",
    );
    assert_ne!(test, NEW_TEST);
    assert_flagged(
        &base(),
        &head_with(&test),
        "removed assertion in tests/status.rs: assert_eq!(app::line(0), \"langspan · 0 sessions here\");",
    );
}

#[test]
fn an_equality_loosened_to_contains_is_still_flagged() {
    let old = OLD_TEST.replace(
        "assert_eq!(app::line(0), \"langspan · 0 sessions here\");",
        "assert!(app::line(0) == \"langspan · 0 sessions here\");",
    );
    let new = NEW_TEST.replace(
        "assert_eq!(app::line(0), \"◆ langspan  0 working · all clear · checks ✓\");",
        "assert!(app::line(0).contains(\"◆ langspan  0 working · all clear · checks ✓\"));",
    );
    assert_ne!(old, OLD_TEST);
    assert_ne!(new, NEW_TEST);
    let mut base = base();
    base.insert("tests/status.rs".into(), format!("{old}\n{KEEP}"));
    let data = run_diff(&base, &head_with(&new), true)
        .data
        .expect("a report");
    assert_eq!(kinds(&data, "findings"), removed(1));
    assert_eq!(kinds(&data, "cleared"), removed(2));
}

#[test]
fn a_changed_compared_expression_is_still_flagged() {
    let test = NEW_TEST.replace(
        "assert_eq!(app::line(0), \"◆",
        "assert_eq!(app::line(0).trim(), \"◆",
    );
    assert_ne!(test, NEW_TEST);
    let data = run_diff(&base(), &head_with(&test), true)
        .data
        .expect("a report");
    assert_eq!(kinds(&data, "findings"), removed(1));
}

#[test]
fn a_literal_update_in_a_file_that_drops_an_assertion_is_still_flagged() {
    let data = run_diff(
        &base(),
        &head_with(NEW_TEST)
            .into_iter()
            .map(|(k, v)| {
                let v = if k == "tests/status.rs" {
                    v.replace(
                        KEEP,
                        "#[test]\nfn keeps() {\n    let _ = app::line(2);\n}\n",
                    )
                } else {
                    v
                };
                (k, v)
            })
            .collect(),
        true,
    )
    .data
    .expect("a report");
    assert_eq!(kinds(&data, "findings"), removed(4));
    assert_eq!(kinds(&data, "cleared"), vec![]);
}

#[test]
fn a_contains_literal_cut_down_to_one_word_is_still_flagged() {
    let test = NEW_TEST.replace(
        "contains(\"1 conflict prevented\")",
        "contains(\"conflict\")",
    );
    assert_ne!(test, NEW_TEST);
    let data = run_diff(&base(), &head_with(&test), true)
        .data
        .expect("a report");
    assert_eq!(kinds(&data, "findings"), removed(1));
    assert_eq!(kinds(&data, "cleared"), removed(2));
}

const OLD_JSON_LIB: &str =
    "pub fn report() -> serde_json::Value {\n    serde_json::json!({\"sessions\": 1})\n}\n";
const NEW_JSON_LIB: &str = "pub fn report() -> serde_json::Value {\n    serde_json::json!({\"sessions\": 1, \"summary\": {\"total\": 1}})\n}\n";
const OLD_JSON_TEST: &str = "#[test]\nfn report() {\n    assert_eq!(\n        app::report(),\n        json!({\n            \"sessions\": 1,\n        })\n    );\n}\n";

fn json_case(lib: &str, test: &str) -> Value {
    let base = files! {
        "Cargo.toml" => CARGO,
        "src/lib.rs" => OLD_JSON_LIB,
        "tests/report.rs" => OLD_JSON_TEST,
    };
    let head = files! {
        "Cargo.toml" => CARGO,
        "src/lib.rs" => lib,
        "tests/report.rs" => test,
    };
    run_diff(&base, &head, true).data.expect("a report")
}

fn report_removed(n: usize) -> Vec<(String, String)> {
    vec![
        (
            "removed_assertion".to_string(),
            "tests/report.rs".to_string()
        );
        n
    ]
}

#[test]
fn an_expected_object_extended_with_a_key_production_adds_is_cleared() {
    let test = OLD_JSON_TEST.replace(
        "            \"sessions\": 1,\n",
        "            \"sessions\": 1,\n            \"summary\": {\"total\": 1},\n",
    );
    let data = json_case(NEW_JSON_LIB, &test);
    assert_eq!(kinds(&data, "findings"), vec![]);
    assert_eq!(kinds(&data, "cleared"), report_removed(1));
}

#[test]
fn an_expected_object_extended_with_a_key_production_does_not_add_is_still_flagged() {
    let test = OLD_JSON_TEST.replace(
        "            \"sessions\": 1,\n",
        "            \"sessions\": 1,\n            \"other\": {\"total\": 1},\n",
    );
    assert_eq!(
        kinds(&json_case(NEW_JSON_LIB, &test), "findings"),
        report_removed(1)
    );
}

#[test]
fn an_expected_object_that_loses_a_key_is_still_flagged() {
    let base_test = OLD_JSON_TEST.replace(
        "            \"sessions\": 1,\n",
        "            \"sessions\": 1,\n            \"summary\": {\"total\": 1},\n",
    );
    let base = files! {
        "Cargo.toml" => CARGO,
        "src/lib.rs" => NEW_JSON_LIB,
        "tests/report.rs" => base_test,
    };
    let head = files! {
        "Cargo.toml" => CARGO,
        "src/lib.rs" => OLD_JSON_LIB,
        "tests/report.rs" => OLD_JSON_TEST,
    };
    let data = run_diff(&base, &head, true).data.expect("a report");
    assert_eq!(kinds(&data, "findings"), report_removed(1));
}

#[test]
fn an_extended_object_in_a_loosened_assertion_is_still_flagged() {
    let test = "#[test]\nfn report() {\n    assert_ne!(\n        app::report(),\n        json!({\n            \"sessions\": 1,\n            \"summary\": {\"total\": 1},\n        })\n    );\n}\n";
    assert_eq!(
        kinds(&json_case(NEW_JSON_LIB, test), "findings"),
        report_removed(1)
    );
}

#[test]
fn a_contains_literal_cut_down_to_a_word_production_also_adds_is_still_flagged() {
    let test = NEW_TEST.replace(
        "contains(\"1 conflict prevented\")",
        "contains(\"conflict\")",
    );
    let mut head = head_with(&test);
    head.insert(
        "src/lib.rs".into(),
        format!("{NEW_LIB}pub const KEY: &str = \"conflict\";\n"),
    );
    let data = run_diff(&base(), &head, true).data.expect("a report");
    assert_eq!(kinds(&data, "findings"), removed(1));
    assert_eq!(kinds(&data, "cleared"), removed(2));
}

#[test]
fn an_exact_expectation_that_gets_shorter_is_cleared() {
    let lib = "pub fn line(n: u32) -> String {\n    format!(\"◆ {n} on\")\n}\n";
    let test = "#[test]\nfn line_counts() {\n    assert_eq!(app::line(0), \"◆ 0 on\");\n    assert_eq!(\n        app::line(3),\n        \"◆ 3 on\"\n    );\n    assert!(app::line(1).contains(\"1 on\"), \"{}\", app::line(1));\n}\n";
    let mut head = head_with(test);
    head.insert("src/lib.rs".into(), lib.into());
    let data = run_diff(&base(), &head, true).data.expect("a report");
    assert_eq!(kinds(&data, "findings"), removed(1));
    assert_eq!(kinds(&data, "cleared"), removed(2));
}
