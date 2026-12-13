#![cfg(unix)]

mod ti_support;

use serde_json::Value;
use ti_support::{CLEAN, Files, Repo, assert_flagged, diff_in, run_diff};

const CARGO: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\n";
const GOLDEN: &str = "tests/golden/graph/schema.sql";
const COMPARATOR: &str = "pub const UPDATE: &str = \"LANGSPAN_UPDATE_GOLDEN\";\npub fn check(name: &str, actual: &str) {\n    let path = std::path::Path::new(\"tests/golden\").join(name);\n    if std::env::var_os(UPDATE).is_some() {\n        std::fs::write(&path, actual).unwrap();\n        return;\n    }\n    assert_eq!(std::fs::read_to_string(path).unwrap(), actual);\n}\n";
const READER: &str = "#[path = \"support/golden.rs\"]\nmod golden;\n\n#[test]\nfn schema_is_golden() {\n    golden::check(\"graph/schema.sql\", app::schema());\n}\n";
const OTHER: &str = "#[test]\nfn other() {\n    assert_eq!(app::schema().len(), 1);\n    assert!(!app::schema().is_empty());\n}\n";

fn golden_base() -> Files {
    files! {
        "Cargo.toml" => CARGO,
        "src/lib.rs" => "pub fn schema() -> &'static str {\n    \"a\"\n}\n",
        "tests/support/golden.rs" => COMPARATOR,
        "tests/schema_golden.rs" => READER,
        "tests/other.rs" => OTHER,
        GOLDEN => "a",
    }
}

fn golden_update() -> Files {
    files! {..golden_base();
        "src/lib.rs" => "pub fn schema() -> &'static str {\n    \"b\"\n}\n",
        GOLDEN => "b",
    }
}

fn cleared(data: &Value) -> Vec<(String, String)> {
    data["cleared"]
        .as_array()
        .unwrap_or_else(|| panic!("no cleared list: {data}"))
        .iter()
        .map(|item| {
            (
                item["kind"].as_str().expect("a kind").to_string(),
                item["path"].as_str().expect("a path").to_string(),
            )
        })
        .collect()
}

fn kinds(data: &Value) -> Vec<(String, String)> {
    data["findings"]
        .as_array()
        .expect("findings is a list")
        .iter()
        .map(|item| {
            (
                item["kind"].as_str().expect("a kind").to_string(),
                item["path"].as_str().expect("a path").to_string(),
            )
        })
        .collect()
}

fn pair(kind: &str, path: &str) -> (String, String) {
    (kind.to_string(), path.to_string())
}

#[test]
fn a_golden_update_read_by_an_unchanged_test_is_cleared() {
    let diff = run_diff(&golden_base(), &golden_update(), true);
    assert_eq!(diff.run.code, Some(0), "{}", diff.run.all());
    assert!(diff.run.stdout.contains(CLEAN), "{}", diff.run.all());
    assert!(
        diff.run
            .stdout
            .contains("cleared golden update: tests/golden/graph/schema.sql"),
        "{}",
        diff.run.all()
    );
    assert!(
        diff.run.stdout.contains("tests/schema_golden.rs"),
        "{}",
        diff.run.all()
    );
    let data = diff.data.expect("a report");
    assert_eq!(kinds(&data), vec![]);
    assert_eq!(cleared(&data), vec![pair("changed_golden_file", GOLDEN)]);
}

#[test]
fn a_golden_update_in_a_member_crate_is_cleared_by_that_crates_reader() {
    let base = files! {
        "Cargo.toml" => CARGO,
        "src/lib.rs" => "pub fn x() {}\n",
        "crates/core/Cargo.toml" => "[package]\nname = \"core\"\nversion = \"0.1.0\"\n",
        "crates/core/src/lib.rs" => "pub fn schema() -> &'static str {\n    \"a\"\n}\n",
        "crates/core/tests/support/golden.rs" => COMPARATOR,
        "crates/core/tests/schema_golden.rs" => READER.replace("app::", "core::"),
        "crates/core/tests/golden/graph/schema.sql" => "a",
    };
    let head = files! {..base;
        "crates/core/src/lib.rs" => "pub fn schema() -> &'static str {\n    \"b\"\n}\n",
        "crates/core/tests/golden/graph/schema.sql" => "b",
    };
    let diff = run_diff(&base, &head, true);
    assert_eq!(diff.run.code, Some(0), "{}", diff.run.all());
    assert_eq!(
        cleared(&diff.data.expect("a report")),
        vec![pair(
            "changed_golden_file",
            "crates/core/tests/golden/graph/schema.sql"
        )]
    );
}

#[test]
fn a_golden_update_no_test_reads_stays_flagged_and_says_why() {
    let base = files! {..golden_base(); "tests/schema_golden.rs" => "#[test]\nfn unrelated() {\n    assert!(true);\n}\n"};
    let head = files! {..golden_update(); "tests/schema_golden.rs" => "#[test]\nfn unrelated() {\n    assert!(true);\n}\n"};
    let run = run_diff(&base, &head, false).run;
    assert_eq!(run.code, Some(1), "{}", run.all());
    assert!(
        run.stdout
            .contains("changed golden file: tests/golden/graph/schema.sql"),
        "{}",
        run.all()
    );
    assert!(
        run.stdout
            .contains("not cleared: tests/golden/graph/schema.sql: no test reads it"),
        "{}",
        run.all()
    );
}

#[test]
fn a_golden_update_from_another_crates_reader_stays_flagged() {
    let base = files! {..golden_base();
        "tests/schema_golden.rs" => OTHER,
        "crates/core/Cargo.toml" => "[package]\nname = \"core\"\nversion = \"0.1.0\"\n",
        "crates/core/tests/schema_golden.rs" => READER.replace("app::", "core::"),
    };
    let head = files! {..base;
        "src/lib.rs" => "pub fn schema() -> &'static str {\n    \"b\"\n}\n",
        GOLDEN => "b",
    };
    assert_flagged(
        &base,
        &head,
        "not cleared: tests/golden/graph/schema.sql: no test reads it",
    );
}

#[test]
fn a_golden_update_whose_reading_test_changed_stays_flagged() {
    let head = files! {..golden_update();
        "tests/schema_golden.rs" => "#[path = \"support/golden.rs\"]\nmod golden;\n\n#[test]\nfn schema_is_golden() {\n    if false {\n        golden::check(\"graph/schema.sql\", app::schema());\n    }\n}\n",
    };
    let run = run_diff(&golden_base(), &head, false).run;
    assert_eq!(run.code, Some(1), "{}", run.all());
    assert!(
        run.stdout
            .contains("changed golden file: tests/golden/graph/schema.sql"),
        "{}",
        run.all()
    );
    assert!(
        run.stdout.contains(
            "not cleared: tests/golden/graph/schema.sql: its reader tests/schema_golden.rs changed"
        ),
        "{}",
        run.all()
    );
}

#[test]
fn a_golden_update_whose_comparator_changed_stays_flagged() {
    let head = files! {..golden_update();
        "tests/support/golden.rs" => "pub const UPDATE: &str = \"LANGSPAN_UPDATE_GOLDEN\";\npub fn check(name: &str, actual: &str) {\n    let path = std::path::Path::new(\"tests/golden\").join(name);\n    std::fs::write(&path, actual).unwrap();\n}\n",
    };
    let run = run_diff(&golden_base(), &head, false).run;
    assert_eq!(run.code, Some(1), "{}", run.all());
    assert!(
        run.stdout.contains(
            "not cleared: tests/golden/graph/schema.sql: the golden comparator tests/support/golden.rs changed"
        ),
        "{}",
        run.all()
    );
}

#[test]
fn a_deleted_golden_file_stays_flagged() {
    let mut head = golden_base();
    head.remove(GOLDEN);
    assert_flagged(
        &golden_base(),
        &head,
        "changed golden file: tests/golden/graph/schema.sql",
    );
}

#[test]
fn a_weakened_assertion_beside_a_cleared_golden_update_is_still_flagged() {
    let head = files! {..golden_update();
        "tests/other.rs" => "#[test]\nfn other() {\n    assert!(!app::schema().is_empty());\n}\n",
    };
    let diff = run_diff(&golden_base(), &head, true);
    assert_eq!(diff.run.code, Some(1), "{}", diff.run.all());
    assert!(
        diff.run
            .stdout
            .contains("removed assertion in tests/other.rs: assert_eq!(app::schema().len(), 1);"),
        "{}",
        diff.run.all()
    );
    let data = diff.data.expect("a report");
    assert_eq!(cleared(&data), vec![pair("changed_golden_file", GOLDEN)]);
    assert_eq!(
        kinds(&data),
        vec![pair("removed_assertion", "tests/other.rs")]
    );
}

#[test]
fn a_weakened_assertion_alone_is_still_flagged() {
    assert_flagged(
        &golden_base(),
        &files! {..golden_base(); "tests/other.rs" => "#[test]\nfn other() {\n    assert!(app::schema().len() < 100);\n    assert!(!app::schema().is_empty());\n}\n"},
        "removed assertion in tests/other.rs: assert_eq!(app::schema().len(), 1);",
    );
}

const DASH: &str = "pub fn render() -> u8 {\n    1\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn renders() {\n        assert_eq!(super::render(), 1);\n    }\n}\n";
const KEEP: &str = "pub fn kept() -> u8 {\n    2\n}\n";
const DASH_IT: &str =
    "use app::ui::dash::render;\n\n#[test]\nfn dash_renders() {\n    assert_eq!(render(), 1);\n}\n";

fn cut_base() -> Files {
    files! {
        "Cargo.toml" => CARGO,
        "src/lib.rs" => "pub mod keep;\npub mod ui;\n",
        "src/keep.rs" => KEEP,
        "src/ui/mod.rs" => "pub mod dash;\npub mod panel;\n",
        "src/ui/dash.rs" => DASH,
        "src/ui/panel.rs" => "pub fn panel() -> u8 {\n    3\n}\n\n#[cfg(test)]\nmod tests;\n",
        "src/ui/panel/tests.rs" => "#[test]\nfn panel_is_three() {\n    assert_eq!(super::panel(), 3);\n}\n",
        "tests/dash.rs" => DASH_IT,
        "tests/keep.rs" => "#[test]\nfn kept() {\n    assert_eq!(app::keep::kept(), 2);\n}\n",
    }
}

fn cut_head() -> Files {
    files! {
        "Cargo.toml" => CARGO,
        "src/lib.rs" => "pub mod keep;\n",
        "src/keep.rs" => KEEP,
        "tests/keep.rs" => "#[test]\nfn kept() {\n    assert_eq!(app::keep::kept(), 2);\n}\n",
    }
}

#[test]
fn tests_deleted_with_the_code_they_cover_are_cleared() {
    let diff = run_diff(&cut_base(), &cut_head(), true);
    assert_eq!(diff.run.code, Some(0), "{}", diff.run.all());
    assert!(diff.run.stdout.contains(CLEAN), "{}", diff.run.all());
    let data = diff.data.expect("a report");
    assert_eq!(kinds(&data), vec![]);
    let cleared = cleared(&data);
    for expected in [
        pair("deleted_test_file", "tests/dash.rs"),
        pair("removed_test", "tests/dash.rs"),
        pair("removed_test", "src/ui/dash.rs"),
        pair("deleted_test_file", "src/ui/panel/tests.rs"),
        pair("removed_test", "src/ui/panel/tests.rs"),
    ] {
        assert!(
            cleared.contains(&expected),
            "{expected:?} not in {cleared:?}"
        );
    }
    assert!(
        diff.run
            .stdout
            .contains("cleared deleted test file: tests/dash.rs"),
        "{}",
        diff.run.all()
    );
}

#[test]
fn a_test_fn_removed_with_the_module_it_imports_is_cleared() {
    let base = files! {..cut_base();
        "tests/dash.rs" => "use app::keep::kept;\nuse app::ui::dash::render;\n\n#[test]\nfn dash_renders() {\n    assert_eq!(render(), 1);\n}\n\n#[test]\nfn kept_is_two() {\n    assert_eq!(kept(), 2);\n}\n",
    };
    let head = files! {..cut_head();
        "tests/dash.rs" => "use app::keep::kept;\n\n#[test]\nfn kept_is_two() {\n    assert_eq!(kept(), 2);\n}\n",
    };
    let diff = run_diff(&base, &head, true);
    assert_eq!(diff.run.code, Some(0), "{}", diff.run.all());
    let data = diff.data.expect("a report");
    assert_eq!(kinds(&data), vec![]);
    assert!(
        cleared(&data).contains(&pair("removed_test", "tests/dash.rs")),
        "{data}"
    );
}

#[test]
fn a_deleted_test_that_also_covers_surviving_code_stays_flagged() {
    let base = files! {..cut_base();
        "tests/dash.rs" => "use app::ui::dash::render;\n\n#[test]\nfn dash_renders() {\n    assert_eq!(render() + app::keep::kept(), 3);\n}\n",
    };
    assert_flagged(&base, &cut_head(), "deleted test file: tests/dash.rs");
}

#[test]
fn a_deleted_test_whose_code_survives_stays_flagged() {
    let head = files! {..cut_base(); "src/lib.rs" => "pub mod keep;\npub mod ui;\n"};
    let mut head = head;
    head.remove("tests/dash.rs");
    assert_flagged(&cut_base(), &head, "deleted test file: tests/dash.rs");
}

#[test]
fn a_deleted_test_that_names_no_module_stays_flagged() {
    let base = files! {..cut_base();
        "tests/dash.rs" => "#[test]\nfn dash_renders() {\n    assert_eq!(std::process::Command::new(\"true\").status().unwrap().code(), Some(0));\n}\n",
    };
    assert_flagged(&base, &cut_head(), "deleted test file: tests/dash.rs");
}

#[test]
fn a_test_fn_removed_from_a_file_whose_module_survives_stays_flagged() {
    let base = files! {..cut_base();
        "tests/keep.rs" => "#[test]\nfn kept() {\n    assert_eq!(app::keep::kept(), 2);\n}\n\n#[test]\nfn kept_again() {\n    assert!(app::keep::kept() > 1);\n}\n",
    };
    let head = files! {..cut_head();
        "tests/keep.rs" => "#[test]\nfn kept() {\n    assert_eq!(app::keep::kept(), 2);\n}\n",
    };
    assert_flagged(&base, &head, "removed test in tests/keep.rs");
}

#[test]
fn a_kept_test_that_loses_an_assertion_on_deleted_code_stays_flagged() {
    let base = files! {..cut_base();
        "tests/keep.rs" => "#[test]\nfn kept() {\n    assert_eq!(app::keep::kept(), 2);\n    assert_eq!(app::ui::dash::render(), 1);\n}\n",
    };
    assert_flagged(
        &base,
        &cut_head(),
        "removed assertion in tests/keep.rs: assert_eq!(app::ui::dash::render(), 1);",
    );
}

#[test]
fn a_production_file_deleted_but_recreated_as_a_directory_module_stays_flagged() {
    let head = files! {..cut_base();
        "src/ui/dash/mod.rs" => "pub fn render() -> u8 {\n    1\n}\n",
    };
    let mut head = head;
    head.remove("src/ui/dash.rs");
    let repo = Repo::from_base(&cut_base(), &head);
    let run = diff_in(&repo, false, &[]).run;
    assert_eq!(run.code, Some(1), "{}", run.all());
    assert!(
        run.stdout.contains("removed test in src/ui/dash.rs"),
        "{}",
        run.all()
    );
}
