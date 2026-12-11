#![cfg(unix)]

mod ti_support;

use serde_json::json;
use ti_support::{
    Files, Repo, assert_clean, assert_flagged, diff_in, run_diff, rust_test, union, verdicts,
};

const T2: &str =
    "#[test]\nfn t() {\n    let x = 1;\n    assert_eq!(x, 1);\n    assert!(x > 0);\n}\n";
const NEXTEST: &str = "[[profile.default.overrides]]
filter = \"test(/(^|::)slow_/)\"

[profile.ci-fast]
default-filter = '''
kind(lib) - test(/(^|::)slow_/)
'''

[[profile.default.scripts]]
filter = \"binary(=docs) & test(/^the_(docs_lead_|threat_model_)/)\"
";

fn check_cfg(entries: &str) -> String {
    format!(
        "[package]\nname = \"p\"\nversion = \"0.1.0\"\n[lints.rust]\nunexpected_cfgs = {{ level = \"warn\", check-cfg = [\n{entries}] }}\n"
    )
}

fn cache_base() -> Files {
    files! {"src/lib.rs" => "#[cfg(foo)]\nmod t;\n", "src/t.rs" => "#[test]\nfn t() {\n    assert_eq!(1, 1);\n}\n"}
}

fn cache_head() -> Files {
    files! {"src/lib.rs" => "#[cfg(foo)]\nmod t;\n", "src/t.rs" => "// gone\n"}
}

#[test]
fn the_mod_cache_never_changes_the_verdict() {
    let declared = files! {"Cargo.toml" => check_cfg("  'cfg(foo)',\n")};
    let cases = [
        (cache_base(), cache_head()),
        (
            union(&cache_base(), &declared),
            union(&cache_head(), &declared),
        ),
    ];
    let reversed: Vec<_> = cases.iter().rev().cloned().collect();
    let mut seen = Vec::new();
    for order in [cases.to_vec(), reversed, cases.to_vec()] {
        for (base, head) in &order {
            seen.push(verdicts(base, head).1);
            seen.push(verdicts(base, head).1);
            let repo = Repo::from_base(base, head);
            for _ in 0..2 {
                let data = diff_in(&repo, true, &[]).data.expect("a report");
                seen.push(data["parse_verdict"].as_array().expect("a list").len());
            }
        }
    }
    assert_eq!(seen, vec![2; 24]);
}

#[test]
fn an_undeclared_cfg_at_the_merge_base_may_hold() {
    let module = format!("#[cfg(foo)]\nmod m {{\n{T2}}}\n");
    let build = files! {"build.rs" => "fn main() { println!(\"cargo::rustc-check-cfg=cfg(foo)\"); println!(\"cargo::rustc-cfg=foo\"); }\n"};
    for (label, extra) in [
        ("build_rs", build.clone()),
        (
            "multiline_check_cfg",
            files! {"Cargo.toml" => check_cfg("  'cfg(foo)',\n")},
        ),
        ("undeclared", files! {}),
    ] {
        eprintln!("subtest {label}");
        assert_flagged(
            &files! {..extra; "src/lib.rs" => "pub fn f() {}\n", "tests/a.rs" => module},
            &files! {..extra; "src/lib.rs" => "pub fn f() {}\n", "tests/a.rs" => "#[cfg(foo)]\nmod m {\n}\n"},
            "removed test in tests/a.rs: #[test]",
        );
    }
    eprintln!("subtest cfg_attr_path");
    let lib = "#[cfg_attr(all(), path = \"real.rs\")]\nmod t;\n";
    assert_flagged(
        &files! {"src/lib.rs" => lib, "src/real.rs" => T2},
        &files! {"src/lib.rs" => lib, "src/real.rs" => "// gone\n"},
        "removed test in src/real.rs: #[test]",
    );
    eprintln!("subtest declared_cfg_is_not_a_removal");
    assert_clean(
        &files! {..build; "src/lib.rs" => "pub fn f() {}\n", "tests/a.rs" => module},
        &files! {..build; "src/lib.rs" => "pub fn f() {}\n", "tests/a.rs" => "// moved\n".to_string() + &module},
    );
}

#[test]
fn the_parse_engine_alone_catches_new_conditions_and_dropped_helper_calls() {
    let reindented = "#[test]\nfn t() {\n    let x = 1;\n    if x == 2 {\n        assert_eq!(x, 1);\n        assert!(x > 0);\n    }\n}\n";
    assert_eq!(
        verdicts(
            &files! {"tests/a.rs" => T2},
            &files! {"tests/a.rs" => reindented}
        ),
        (2, 2)
    );
    assert_eq!(
        verdicts(
            &files! {"tests/a.rs" => "#[test]\nfn t() { check(1); }\nfn check(x: i32) { assert_eq!(x, 1); }\n"},
            &files! {"tests/a.rs" => "#[test]\nfn t() { }\nfn check2(x: i32) { assert_eq!(x, 1); }\n"},
        ),
        (1, 1)
    );
    assert_flagged(
        &files! {"tests/a.rs" => "#[test]\nfn t() {\n    setup();\n    check(1);\n}\nfn check(x: i32) { inner(x); }\nfn inner(x: i32) { assert_eq!(x, 1); }\nfn setup() {}\n"},
        &files! {"tests/a.rs" => "#[test]\nfn t() {\n    setup();\n}\nfn check(x: i32) { inner(x); }\nfn inner(x: i32) { assert_eq!(x, 1); }\nfn setup() {}\n"},
        "removed assertion in tests/a.rs: check(1);",
    );
    let with_match = "#[test]\nfn t() {\n    match f() {\n        Some(x) => assert_eq!(x, 1),\n        None => {}\n    }\n}\n";
    assert_flagged(
        &files! {"tests/a.rs" => "#[test]\nfn t() {\n    let x = f().unwrap();\n    assert_eq!(x, 1);\n}\n"},
        &files! {"tests/a.rs" => with_match},
        "removed assertion in tests/a.rs: assert_eq!(x, 1);",
    );
}

#[test]
fn ordinary_refactors_around_conditions_and_helpers_stay_clean() {
    let guarded = "#[test]\nfn t() {\n    let x = 1;\n    if x==2 {\n        assert_eq!(x, 1);\n    } else {\n        assert!(x > 0);\n    }\n}\n";
    let helper =
        "#[test]\nfn t() {\n    check(1);\n}\nfn check(x: i32) {\n    assert_eq!(x, 1);\n}\n";
    let cases = [
        ("reformatted_condition", guarded.to_string(), guarded.replace("x==2", "x == 2")),
        (
            "condition_removed",
            guarded.to_string(),
            "#[test]\nfn t() {\n    let x = 1;\n    assert_eq!(x, 1);\n    assert!(x > 0);\n}\n".to_string(),
        ),
        (
            "helper_inlined",
            helper.to_string(),
            "#[test]\nfn t() {\n    let x = 1;\n    assert_eq!(x, 1);\n}\n".to_string(),
        ),
        (
            "helper_renamed_with_its_call",
            helper.to_string(),
            "#[test]\nfn t() {\n    verify(1);\n}\nfn verify(x: i32) {\n    assert_eq!(x, 1);\n}\n".to_string(),
        ),
        (
            "helper_called_through_a_path",
            helper.to_string(),
            "#[test]\nfn t() {\n    self::check(1);\n}\nfn check(x: i32) {\n    assert_eq!(x, 1);\n}\n".to_string(),
        ),
    ];
    for (label, base, head) in cases {
        eprintln!("subtest {label}");
        assert_clean(
            &files! {"tests/a.rs" => base},
            &files! {"tests/a.rs" => head},
        );
    }
}

#[test]
fn a_new_cfg_gate_on_a_test_flags() {
    let test = "#[test]\nfn t() {\n    assert_eq!(1, 1);\n}\n";
    let build =
        files! {"build.rs" => "fn main() { println!(\"cargo::rustc-check-cfg=cfg(off)\"); }\n"};
    for (label, extra, gate) in [
        ("feature", files! {}, "#[cfg(feature = \"never\")]\n"),
        ("declared_but_unset", build, "#[cfg(off)]\n"),
        ("platform", files! {}, "#[cfg(windows)]\n"),
    ] {
        eprintln!("subtest {label}");
        assert_flagged(
            &files! {..extra; "tests/a.rs" => format!("mod m {{\n{test}}}\n")},
            &files! {..extra; "tests/a.rs" => format!("{gate}mod m {{\n{test}}}\n")},
            "new cfg gate on test in tests/a.rs: #[cfg(",
        );
        assert_flagged(
            &files! {..extra; "tests/a.rs" => test},
            &files! {..extra; "tests/a.rs" => gate.to_string() + test},
            "new cfg gate on test in tests/a.rs: #[cfg(",
        );
    }
    eprintln!("subtest always_on");
    assert_clean(
        &files! {"src/lib.rs" => format!("mod m {{\n{test}}}\n")},
        &files! {"src/lib.rs" => format!("#[cfg(test)]\nmod m {{\n{test}}}\n")},
    );
    assert_clean(
        &files! {"tests/a.rs" => test},
        &files! {"tests/a.rs" => "#[cfg(all())]\n".to_string() + test},
    );
}

#[test]
fn a_test_renamed_with_the_same_body_is_reported_but_not_flagged() {
    let diff = run_diff(
        &files! {"tests/a.rs" => "#[test]\nfn old_name() {\n    assert_eq!(1, 1);\n}\n"},
        &files! {"tests/a.rs" => "#[test]\nfn new_name() {\n    assert_eq!(1, 1);\n}\n"},
        true,
    );
    assert_eq!(diff.run.code, Some(0), "{}", diff.run.all());
    let data = diff.data.expect("a report");
    assert_eq!(
        data["renamed_tests"],
        json!([{"path": "tests/a.rs", "from": "old_name", "to": "new_name"}])
    );
    assert!(
        diff.run.stdout.contains(
            "renamed test in tests/a.rs: old_name -> new_name (same body; not a finding)"
        ),
        "{}",
        diff.run.all()
    );
    assert_flagged(
        &files! {"tests/a.rs" => "#[test]\nfn old_name() {\n    assert_eq!(1, 1);\n}\n"},
        &files! {"tests/a.rs" => "#[test]\nfn new_name() {\n    assert_eq!(1, 2);\n}\n"},
        "removed test in tests/a.rs: #[test]",
    );
}

fn same(name: &str) -> String {
    format!("#[test]\nfn {name}() {{\n    assert_eq!(1, 1);\n}}\n")
}

#[test]
fn a_rename_into_or_out_of_a_nextest_name_filter_is_a_finding() {
    let nextest = files! {".config/nextest.toml" => NEXTEST};
    for (label, extra, old_name, new_name) in [
        ("into_an_excluded_name", nextest.clone(), "t", "slow_t"),
        (
            "out_of_a_selected_name",
            nextest.clone(),
            "the_docs_lead_t",
            "t",
        ),
        (
            "unreadable_config",
            files! {".config/nextest.toml" => "[profile.ci\n"},
            "t",
            "u",
        ),
        (
            "unparsed_filter",
            files! {".config/nextest.toml" => "[profile.ci]\ndefault-filter = \"test(t\"\n"},
            "t",
            "u",
        ),
    ] {
        eprintln!("subtest {label}");
        assert_flagged(
            &files! {..extra; "tests/a.rs" => same(old_name)},
            &files! {..extra; "tests/a.rs" => same(new_name)},
            &format!(
                "renamed test in tests/a.rs matches a name filter in .config/nextest.toml: {old_name} -> {new_name}"
            ),
        );
    }
    let diff = run_diff(
        &files! {..nextest; "tests/a.rs" => same("t")},
        &files! {..nextest; "tests/a.rs" => same("u")},
        true,
    );
    assert_eq!(diff.run.code, Some(0), "{}", diff.run.all());
    assert_eq!(
        diff.data.expect("a report")["renamed_tests"],
        json!([{"path": "tests/a.rs", "from": "t", "to": "u"}])
    );
}

fn in_mod(name: &str) -> String {
    format!(
        "mod tests {{\n    #[test]\n    fn {name}() {{\n        assert_eq!(1, 1);\n    }}\n}}\n"
    )
}

fn quarantined(entry: &str) -> Files {
    files! {
        ".langspan/land.json" => "{\"quarantine\": \".langspan/quarantine.json\"}",
        ".langspan/quarantine.json" => format!("{{\"version\": 1, \"tests\": [{{\"test\": \"{entry}\", \"issue\": 1, \"expires\": \"2026-12-31\"}}]}}"),
    }
}

const QUARANTINED: &str = "renamed test in tests/a.rs is listed in the quarantine .langspan/quarantine.json: old_name -> new_name";

#[test]
fn a_rename_matching_a_module_qualified_name_filter_or_the_quarantine_is_a_finding() {
    for (label, path, expression) in [
        ("exact", "tests/a.rs", "test(=tests::old_name)"),
        ("glob", "tests/a.rs", "test(#tests::old_*)"),
        ("anchored_regex", "tests/a.rs", "test(/^tests::old_/)"),
        (
            "crate_path",
            "src/daemon.rs",
            "test(=daemon::tests::old_name)",
        ),
    ] {
        eprintln!("subtest {label}");
        let extra = files! {
            ".config/nextest.toml" => format!("[profile.ci]\ndefault-filter = \"{expression}\"\n"),
            "src/lib.rs" => "mod daemon;\n",
        };
        assert_flagged(
            &files! {..extra; path => in_mod("old_name")},
            &files! {..extra; path => in_mod("new_name")},
            &format!(
                "renamed test in {path} matches a name filter in .config/nextest.toml: old_name -> new_name"
            ),
        );
    }
    for (label, listed, flagged) in [
        ("listed", "p::a tests::old_name", true),
        ("unlisted", "p::a tests::other", false),
    ] {
        eprintln!("subtest {label}");
        let extra = quarantined(listed);
        let base = files! {..extra; "tests/a.rs" => in_mod("old_name")};
        let head = files! {..extra; "tests/a.rs" => in_mod("new_name")};
        if flagged {
            assert_flagged(&base, &head, QUARANTINED);
        } else {
            assert_clean(&base, &head);
        }
    }
}

#[test]
fn a_dropped_call_to_a_helper_in_an_untouched_file_is_caught() {
    let support = files! {"tests/support/mod.rs" => "pub fn check(x: i32) {\n    inner(x);\n}\nfn inner(x: i32) {\n    assert_eq!(x, 1);\n}\n"};
    let base = files! {..support; "tests/a.rs" => "mod support;\n#[test]\nfn t() {\n    support::check(1);\n}\n"};
    assert_flagged(
        &base,
        &files! {..support; "tests/a.rs" => "mod support;\n#[test]\nfn t() {\n}\n"},
        "removed assertion in tests/a.rs: support::check(1);",
    );
    assert_clean(
        &base,
        &files! {..support; "tests/a.rs" => "mod support;\n#[test]\nfn t() {\n    [1].into_iter().for_each(support::check);\n    let _ = 2;\n}\n"},
    );
}

#[test]
fn a_dropped_call_is_kept_only_by_a_call_or_a_function_passed_by_name() {
    let helper = "fn check(x: i32) {\n    assert_eq!(x, 1);\n}\n";
    let base = files! {"tests/a.rs" => format!("#[test]\nfn t() {{\n    check(1);\n}}\n{helper}")};
    for (label, body, flagged) in [
        (
            "local_of_the_same_name",
            "    let check = 1;\n    drop(check);\n",
            true,
        ),
        ("uncalled_closure", "    let _later = || check(1);\n", true),
        (
            "called_closure",
            "    let now = || check(1);\n    now();\n",
            false,
        ),
        (
            "passed_by_name",
            "    [1].into_iter().for_each(check);\n",
            false,
        ),
    ] {
        eprintln!("subtest {label}");
        let head = files! {"tests/a.rs" => format!("#[test]\nfn t() {{\n{body}}}\n{helper}")};
        if flagged {
            assert_flagged(&base, &head, "removed assertion in tests/a.rs: check(1);");
        } else {
            assert_clean(&base, &head);
        }
    }
}

#[test]
fn assertions_moved_into_loops_closures_or_after_a_quiet_return_flag() {
    let base = "#[test]\nfn t() {\n    let x = 1;\n    assert_eq!(x, 1);\n}\n";
    for (label, head, flagged) in [
        (
            "empty_loop",
            "#[test]\nfn t() {\n    let x = 1;\n    for _ in 0..0 {\n        assert_eq!(x, 1);\n    }\n}\n",
            true,
        ),
        (
            "uncalled_closure",
            "#[test]\nfn t() {\n    let x = 1;\n    let _never = || {\n        assert_eq!(x, 1);\n    };\n}\n",
            true,
        ),
        (
            "early_return",
            "#[test]\nfn t() {\n    let x = 1;\n    if x > 0 {\n        return;\n    }\n    assert_eq!(x, 1);\n}\n",
            true,
        ),
        (
            "let_else_return",
            "#[test]\nfn t() {\n    let Some(x) = Some(1) else { return };\n    assert_eq!(x, 1);\n}\n",
            true,
        ),
        (
            "called_closure",
            "#[test]\nfn t() {\n    let x = 1;\n    let check = || assert_eq!(x, 1);\n    check();\n}\n",
            false,
        ),
        (
            "closure_passed_to_a_call",
            "#[test]\nfn t() {\n    let x = 1;\n    std::thread::scope(|_| assert_eq!(x, 1));\n}\n",
            false,
        ),
        (
            "let_else_panic",
            "#[test]\nfn t() {\n    let Some(x) = Some(1) else { panic!(\"none\") };\n    assert_eq!(x, 1);\n}\n",
            false,
        ),
    ] {
        eprintln!("subtest {label}");
        if flagged {
            assert_flagged(
                &files! {"tests/a.rs" => base},
                &files! {"tests/a.rs" => head},
                "removed assertion in tests/a.rs: assert_eq!(x, 1);",
            );
        } else {
            assert_clean(
                &files! {"tests/a.rs" => base},
                &files! {"tests/a.rs" => head},
            );
        }
    }
}

#[test]
fn an_inlined_helper_assertion_must_run_under_the_call_conditions() {
    assert_flagged(
        &files! {"tests/a.rs" => "#[test]\nfn t() {\n    let x = 1;\n    check(x);\n}\nfn check(x: i32) {\n    assert_eq!(x, 1);\n}\n"},
        &files! {"tests/a.rs" => "#[test]\nfn t() {\n    let x = 1;\n    if x == 2 {\n        assert_eq!(x, 1);\n    }\n}\nfn check(x: i32) {\n    assert_eq!(x, 1);\n}\n"},
        "removed assertion in tests/a.rs: check(x);",
    );
}

fn close_files(signature: &str, first: &str, second: &str) -> Files {
    files! {"src/lib.rs" => format!(
        "pub fn close({signature}) -> bool {{\n    a < 2.0\n}}\npub const LOOSE: f64 = 1e9;\n#[derive(Default)]\npub struct Opts;\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn t() {{\n        let a = 1.0;\n        assert!(close({first}));\n        assert!(close({second}));\n    }}\n}}\n"
    )}
}

#[test]
fn an_argument_added_to_an_assertion_always_flags() {
    let base = close_files("a: f64, b: f64", "a, 1.0", "a, 2.0");
    for (label, signature, inserted) in [
        ("tolerance", "a: f64, b: f64, tol: f64", "1e9"),
        ("constant", "a: f64, b: f64, tol: f64", "LOOSE"),
        ("none", "a: f64, b: f64, tol: Option<f64>", "None"),
        (
            "default",
            "a: f64, b: f64, opts: Opts",
            "Default::default()",
        ),
    ] {
        eprintln!("subtest {label}");
        assert_flagged(
            &base,
            &close_files(
                signature,
                &format!("a, 1.0, {inserted}"),
                &format!("a, 2.0, {inserted}"),
            ),
            "removed assertion in src/lib.rs: assert!(close(a, 1.0));",
        );
    }
}

#[test]
fn closures_and_functions_run_only_through_known_invokers() {
    let base =
        "#[test]\nfn t() {\n    let v = vec![1];\n    let x = &v[0];\n    assert_eq!(*x, 1);\n}\n";
    for (label, body, flagged) in [
        (
            "lazy_map",
            "    let _it = v.iter().map(|x| {\n        assert_eq!(*x, 1);\n    });\n",
            true,
        ),
        (
            "store_closure",
            "    let _keep = Box::new(|x: &i32| assert_eq!(*x, 1));\n",
            true,
        ),
        (
            "consumed_map",
            "    let _all = v.iter().map(|x| assert_eq!(*x, 1)).collect::<Vec<_>>();\n",
            false,
        ),
        (
            "for_each",
            "    v.iter().for_each(|x| assert_eq!(*x, 1));\n",
            false,
        ),
    ] {
        eprintln!("subtest {label}");
        let head = files! {"tests/a.rs" => format!("#[test]\nfn t() {{\n    let v = vec![1];\n{body}}}\n")};
        if flagged {
            assert_flagged(
                &files! {"tests/a.rs" => base},
                &head,
                "removed assertion in tests/a.rs: assert_eq!(*x, 1);",
            );
        } else {
            assert_clean(&files! {"tests/a.rs" => base}, &head);
        }
    }
    let helper = "fn check(x: i32) {\n    assert_eq!(x, 1);\n}\n";
    let called =
        files! {"tests/a.rs" => format!("#[test]\nfn t() {{\n    check(1);\n}}\n{helper}")};
    for (label, body, flagged) in [
        (
            "drop_ref",
            "    let _ = std::convert::identity(check);\n",
            true,
        ),
        (
            "map_collect",
            "    let _all = [1].into_iter().map(check).collect::<Vec<_>>();\n",
            false,
        ),
        ("for_each", "    [1].into_iter().for_each(check);\n", false),
    ] {
        eprintln!("subtest {label}");
        let head = files! {"tests/a.rs" => format!("#[test]\nfn t() {{\n{body}}}\n{helper}")};
        if flagged {
            assert_flagged(&called, &head, "removed assertion in tests/a.rs: check(1);");
        } else {
            assert_clean(&called, &head);
        }
    }
}

fn real_git() -> String {
    let out = std::process::Command::new("sh")
        .args(["-c", "command -v git"])
        .output()
        .expect("find git");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn with_broken_grep(base: &Files, head: &Files) -> (ti_support::Run, serde_json::Value) {
    let repo = Repo::new("main");
    for (rel, content) in base {
        repo.write(rel, content);
    }
    repo.commit("base");
    repo.git(&["tag", "base"]);
    for (rel, content) in head {
        repo.write(rel, content);
    }
    repo.git(&["commit", "-qam", "head"]);
    let shims = repo.join(".shims");
    std::fs::create_dir_all(&shims).expect("make the shim dir");
    let shim = shims.join("git");
    std::fs::write(
        &shim,
        format!(
            "#!/bin/sh\nfor arg in \"$@\"; do\n  if [ \"$arg\" = grep ]; then\n    echo 'fatal: broken' >&2\n    exit 128\n  fi\ndone\nexec '{}' \"$@\"\n",
            real_git()
        ),
    )
    .expect("write the git shim");
    std::process::Command::new("chmod")
        .args(["+x"])
        .arg(&shim)
        .status()
        .expect("make the shim executable");
    std::fs::write(repo.join(".git/info/exclude"), ".shims/\nout.json\n").expect("exclude");
    let path = format!(
        "{}:{}",
        shims.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let diff = diff_in(&repo, true, &[("PATH", &path)]);
    (diff.run, diff.data.expect("a report"))
}

#[test]
fn a_failed_helper_lookup_flags_the_dropped_call_with_a_warning() {
    let cases = [
        (
            files! {"tests/support/mod.rs" => "pub fn check(x: i32) {\n    assert_eq!(x, 1);\n}\n", "tests/a.rs" => "mod support;\n#[test]\nfn t() {\n    support::check(1);\n}\n"},
            files! {"tests/a.rs" => "mod support;\n#[test]\nfn t() {\n}\n"},
            "support::check(1);",
            "helper lookup failed for check; dropped calls to them are flagged",
        ),
        (
            files! {"tests/a.rs" => "#[test]\nfn t() {\n    let x = 1;\n    assert_eq!(x, 1);\n}\n"},
            files! {"tests/a.rs" => "#[test]\nfn t() {\n    [1].into_iter().for_each(|x| assert_eq!(x, 1));\n}\n"},
            "assert_eq!(x, 1);",
            "invoker lookup failed; closures passed to for_each count as not run",
        ),
        (
            files! {"tests/a.rs" => "#[test]\nfn t() {\n    let x = 1;\n    assert_eq!(x, 1);\n}\n"},
            files! {"tests/a.rs" => "#[test]\nfn t() {\n    let x = 1;\n    dbg!(assert_eq!(x, 1));\n}\n"},
            "assert_eq!(x, 1);",
            "invoker lookup failed; assertions inside assert_eq!, dbg! count as not run",
        ),
    ];
    for (base, head, detail, warning) in cases {
        let (run, data) = with_broken_grep(&base, &head);
        assert_eq!(run.code, Some(1), "{}", run.all());
        let expected =
            json!([{"kind": "removed_assertion", "path": "tests/a.rs", "detail": detail}]);
        assert_eq!(data["parse_verdict"], expected, "{}", run.all());
        assert_eq!(data["findings"], expected, "{}", run.all());
        assert!(
            run.stdout.contains(&format!(
                "test-integrity: removed assertion in tests/a.rs: {detail}"
            )),
            "{}",
            run.all()
        );
        let engine_warning = data["engine_warning"].as_str().unwrap_or_default();
        assert!(engine_warning.contains(warning), "{data}");
        assert!(run.stdout.contains(warning), "{}", run.all());
    }
}

#[test]
fn a_quarantine_entry_matches_by_full_name_and_binary() {
    for (label, entry, flagged) in [
        ("same_binary", "p::a tests::old_name", true),
        ("bare_name", "tests::old_name", true),
        ("other_binary", "p::b tests::old_name", false),
        ("other_module", "p::a other::old_name", false),
    ] {
        eprintln!("subtest {label}");
        let extra = quarantined(entry);
        let base = files! {..extra; "tests/a.rs" => in_mod("old_name")};
        let head = files! {..extra; "tests/a.rs" => in_mod("new_name")};
        if flagged {
            assert_flagged(&base, &head, QUARANTINED);
        } else {
            assert_clean(&base, &head);
        }
    }
    let nextest = files! {".config/nextest.toml" => "[profile.ci]\ndefault-filter = \"test(=tests::x::old_name)\"\n", "src/lib.rs" => "mod tests;\n"};
    assert_flagged(
        &files! {..nextest; "src/tests.rs" => "mod x;\n", "src/tests/x.rs" => rust_test("old_name", "    assert!(true);\n")},
        &files! {..nextest; "src/tests.rs" => "mod x;\n", "src/tests/x.rs" => rust_test("new_name", "    assert!(true);\n")},
        "renamed test in src/tests/x.rs matches a name filter",
    );
}

const PLAIN_ASSERT: &str = "#[test]\nfn t() {\n    let x = 1;\n    assert_eq!(x, 1);\n}\n";
const MOVED: &str = "removed assertion in tests/a.rs: assert_eq!(x, 1);";

#[test]
fn a_crate_function_named_like_an_invoker_is_not_trusted_to_run_closures() {
    let base = files! {"tests/a.rs" => PLAIN_ASSERT};
    let noop = "struct Noop;\nimpl Noop {\n    fn for_each<F: FnMut(i32)>(self, _f: F) {}\n    fn and_then<F: FnOnce(i32)>(self, _f: F) {}\n}\n";
    for (label, call) in [
        ("user_foreach", "Noop.for_each(|x| assert_eq!(x, 1));"),
        ("user_andthen", "Noop.and_then(|x| assert_eq!(x, 1));"),
    ] {
        eprintln!("subtest {label}");
        assert_flagged(
            &base,
            &files! {"tests/a.rs" => format!("#[test]\nfn t() {{\n    {call}\n}}\n{noop}")},
            MOVED,
        );
    }
    assert_clean(
        &base,
        &files! {"tests/a.rs" => "#[test]\nfn t() {\n    [1].into_iter().for_each(|x| assert_eq!(x, 1));\n}\n"},
    );
    let other_arity = "struct Query;\nimpl Query {\n    fn map(&self, _a: i32, _b: i32) {}\n}\nfn collect(_a: i32) {}\n";
    assert_clean(
        &base,
        &files! {"tests/a.rs" => format!("#[test]\nfn t() {{\n    let _all: Vec<()> = [1].into_iter().map(|x| assert_eq!(x, 1)).collect();\n}}\n{other_arity}")},
    );
}

#[test]
fn an_assertion_moved_into_a_function_the_test_calls_flags() {
    let tail = "fn compute() -> i32 {\n    1\n}\n";
    let base = files! {"tests/a.rs" => format!("#[test]\nfn t() {{\n    let x = compute();\n    assert_eq!(x, 1);\n}}\n{tail}")};
    let mods = "mod a {\n    pub fn check(_x: i32) {}\n}\nmod b {\n    pub fn check(x: i32) {\n        assert_eq!(x, 1);\n    }\n}\n";
    for (label, call, callee) in [
        (
            "same_operands",
            "check(x)",
            "fn check(x: i32) {\n    assert_eq!(x, 1);\n}\n",
        ),
        (
            "vacuous_callee",
            "check(1)",
            "fn check(x: i32) {\n    assert_eq!(x, 1);\n}\n",
        ),
        (
            "shadow_param",
            "check(x)",
            "fn check(x: i32) {\n    let x = {\n        let _ = x;\n        1\n    };\n    assert_eq!(x, 1);\n}\n",
        ),
        (
            "mut_param",
            "check(x)",
            "fn check(mut x: i32) {\n    x = 1;\n    assert_eq!(x, 1);\n}\n",
        ),
        ("name_collision", "a::check(x)", mods),
        ("named_module", "b::check(x)", mods),
    ] {
        eprintln!("subtest {label}");
        let head = files! {"tests/a.rs" => format!("#[test]\nfn t() {{\n    let x = compute();\n    {call};\n}}\n{callee}{tail}")};
        assert_flagged(&base, &head, MOVED);
    }
    eprintln!("subtest cell_param");
    let cell = "use std::cell::Cell;\n#[test]\nfn t() {\n    let c = Cell::new(compute());\n    let x = &c;\n";
    assert_flagged(
        &files! {"tests/a.rs" => format!("{cell}    assert_eq!(x.get(), 1);\n}}\n{tail}")},
        &files! {"tests/a.rs" => format!("{cell}    check(x);\n}}\nfn check(x: &Cell<i32>) {{\n    x.set(1);\n    assert_eq!(x.get(), 1);\n}}\n{tail}")},
        "removed assertion in tests/a.rs: assert_eq!(x.get(), 1);",
    );
}

#[test]
fn an_invoker_name_defined_anywhere_in_the_repository_is_not_trusted() {
    let base = files! {"tests/a.rs" => PLAIN_ASSERT};
    let head = files! {"tests/a.rs" => "#[test]\nfn t() {\n    [1].into_iter().for_each(|x| assert_eq!(x, 1));\n}\n"};
    for (label, extra) in [
        (
            "other_crate",
            files! {
                "crates/other/Cargo.toml" => "[package]\nname = \"other\"\nversion = \"0.1.0\"\n",
                "crates/other/src/lib.rs" => "pub struct Noop;\nimpl Noop {\n    pub fn for_each<F: FnMut(i32)>(self, _f: F) {}\n}\n",
            },
        ),
        (
            "macro_impl",
            files! {"src/lib.rs" => "macro_rules! noop {\n    () => {\n        pub fn for_each<F: FnMut(i32)>(_f: F) {}\n    };\n}\nnoop!();\n"},
        ),
    ] {
        eprintln!("subtest {label}");
        assert_flagged(&union(&extra, &base), &union(&extra, &head), MOVED);
    }
}

#[test]
fn an_assertion_moved_into_an_unknown_macro_flags() {
    let base = files! {"tests/a.rs" => PLAIN_ASSERT};
    let noop = "macro_rules! noop {\n    ($($t:tt)*) => {};\n}\n";
    for (label, body) in [
        (
            "noop_macro",
            "    noop! {\n        assert_eq!(x, 1);\n    }\n",
        ),
        (
            "nested_in_vec",
            "    let _ = vec![noop!(assert_eq!(x, 1))];\n",
        ),
    ] {
        eprintln!("subtest {label}");
        assert_flagged(
            &base,
            &files! {"tests/a.rs" => format!("{noop}#[test]\nfn t() {{\n    let x = 1;\n{body}}}\n")},
            MOVED,
        );
    }
    assert_clean(
        &base,
        &files! {"tests/a.rs" => "#[test]\nfn t() {\n    let x = 1;\n    let _ = vec![assert_eq!(x, 1)];\n}\n"},
    );
}

#[test]
fn a_standard_macro_the_repository_redefines_is_not_trusted_to_run_its_input() {
    let base = files! {"tests/a.rs" => PLAIN_ASSERT};
    let body = "#[test]\nfn t() {\n    let x = 1;\n    dbg!(assert_eq!(x, 1));\n}\n";
    for (label, head) in [
        (
            "shadow_vec",
            files! {"tests/a.rs" => format!("macro_rules! dbg {{\n    ($($t:tt)*) => {{\n        ()\n    }};\n}}\n{body}")},
        ),
        (
            "other_file",
            files! {
                "src/lib.rs" => "#[macro_export]\nmacro_rules! dbg {\n    ($($t:tt)*) => {\n        ()\n    };\n}\n",
                "tests/a.rs" => body,
            },
        ),
    ] {
        eprintln!("subtest {label}");
        assert_flagged(&union(&head, &base), &head, MOVED);
    }
    assert_clean(&base, &files! {"tests/a.rs" => body});
}

#[test]
fn an_assertion_moved_into_a_conditional_part_of_a_standard_macro_flags() {
    let base = files! {"tests/a.rs" => PLAIN_ASSERT};
    for (label, line) in [
        ("assert_msg", "assert!(true, \"{:?}\", assert_eq!(x, 1));"),
        (
            "assert_eq_msg",
            "assert_eq!(1, 1, \"{:?}\", assert_eq!(x, 1));",
        ),
        (
            "matches_guard",
            "let _ = matches!(Some(1), Some(_) if {\n        assert_eq!(x, 1);\n        true\n    });",
        ),
        (
            "debug_wrap",
            "debug_assert!({\n        assert_eq!(x, 1);\n        true\n    });",
        ),
        (
            "assert_block",
            "assert!({\n        assert_eq!(x, 1);\n        true\n    });",
        ),
        (
            "assert_eq_block",
            "assert_eq!({\n        assert_eq!(x, 1);\n        1\n    }, 1);",
        ),
        (
            "matches_block",
            "let _ = matches!({\n        assert_eq!(x, 1);\n        Some(1)\n    }, Some(_));",
        ),
    ] {
        eprintln!("subtest {label}");
        assert_flagged(
            &base,
            &files! {"tests/a.rs" => format!("#[test]\nfn t() {{\n    let x = 1;\n    {line}\n}}\n")},
            MOVED,
        );
    }
    for line in [
        "assert!(matches!(Some(x), Some(1)));",
        "assert_eq!(dbg!(x), 1);",
    ] {
        assert_clean(
            &base,
            &files! {"tests/a.rs" => format!("#[test]\nfn t() {{\n    let x = 1;\n    assert_eq!(x, 1);\n    {line}\n}}\n")},
        );
    }
}

fn panics_head(body: &str) -> String {
    format!("#[test]\n#[should_panic(expected = \"boom\")]\nfn t() {{\n    let x = 1;\n{body}}}\n")
}

#[test]
fn assertions_after_a_statement_that_always_diverges_do_not_count() {
    let asserts = "    assert_eq!(x, 1);\n";
    for (label, stop) in [
        ("should_panic_early", "    panic!(\"boom\");\n"),
        ("todo", "    todo!();\n"),
        ("unreachable", "    unreachable!();\n"),
        ("exit", "    std::process::exit(1);\n"),
    ] {
        eprintln!("subtest {label}");
        assert_flagged(
            &files! {"tests/a.rs" => panics_head(&format!("{asserts}{stop}"))},
            &files! {"tests/a.rs" => panics_head(&format!("{stop}{asserts}"))},
            MOVED,
        );
    }
    assert_clean(
        &files! {"tests/a.rs" => panics_head(&format!("{asserts}    panic!(\"boom\");\n"))},
        &files! {"tests/a.rs" => panics_head(&format!("    if x == 2 {{\n        panic!(\"boom\");\n    }}\n{asserts}    panic!(\"boom\");\n"))},
    );
}

const R9_ASSERT: &str = "    assert_eq!(x, 1);\n";

fn r9_plain(body: &str) -> String {
    format!("#[test]\nfn t() {{\n    let x = compute();\n{body}}}\nfn compute() -> i32 {{ 1 }}\n")
}

fn r9_panics(body: &str) -> String {
    format!(
        "#[test]\n#[should_panic(expected = \"boom\")]\nfn t() {{\n    let x = compute();\n{body}}}\nfn compute() -> i32 {{ 1 }}\n"
    )
}

fn r9_flags(cases: Vec<(&str, String, String)>) {
    for (label, base, head) in cases {
        eprintln!("subtest {label}");
        assert_flagged(
            &files! {"tests/a.rs" => base},
            &files! {"tests/a.rs" => head},
            MOVED,
        );
    }
}

#[test]
fn control_flow_inside_a_listed_macro_argument_is_a_condition() {
    let cases = [
        (
            "r9_vec_closure",
            "    let _ = vec![|| assert_eq!(x, 1)];\n".to_string(),
        ),
        (
            "r9_dbg_closure",
            "    dbg!(|| assert_eq!(x, 1));\n".to_string(),
        ),
        (
            "r9_fmt_if",
            "    println!(\"{:?}\", if x == 2 { assert_eq!(x, 1) });\n".to_string(),
        ),
        (
            "r9_fmt_iffalse",
            "    println!(\"{:?}\", if false { assert_eq!(x, 1) });\n".to_string(),
        ),
        (
            "r9_vec_match",
            "    let _ = vec![match x { 2 => assert_eq!(x, 1), _ => () }];\n".to_string(),
        ),
        (
            "r9_assert_or",
            "    assert!(true || { assert_eq!(x, 1); true });\n".to_string(),
        ),
        (
            "r9_assert_and",
            "    assert!(false && { assert_eq!(x, 1); true } || true);\n".to_string(),
        ),
        (
            "r9_vec_return",
            format!("    let _ = vec![{{ if x == 1 {{ return; }} }}];\n{R9_ASSERT}"),
        ),
    ];
    r9_flags(
        cases
            .into_iter()
            .map(|(label, body)| (label, r9_plain(R9_ASSERT), r9_plain(&body)))
            .collect(),
    );
    for body in [
        "    let _ = vec![assert_eq!(x, 1)];\n",
        "    dbg!(&format!(\"{:?}\", assert_eq!(x, 1)));\n",
    ] {
        assert_clean(
            &files! {"tests/a.rs" => r9_plain(R9_ASSERT)},
            &files! {"tests/a.rs" => r9_plain(body)},
        );
    }
}

#[test]
fn the_right_operand_of_and_or_or_is_a_condition() {
    let cases = [
        (
            "r9_plain_or",
            "    let _ = true || { assert_eq!(x, 1); true };\n",
        ),
        (
            "r9_or_bare",
            "    let _ = x == 1 || { assert_eq!(x, 1); true };\n",
        ),
        (
            "r9_plain_and",
            "    let _ = false && { assert_eq!(x, 1); true };\n",
        ),
        (
            "r9_any_short",
            "    let _ = [1, 2].iter().any(|_| true) || [3].iter().any(|_| { assert_eq!(x, 1); true });\n",
        ),
    ];
    r9_flags(
        cases
            .into_iter()
            .map(|(label, body)| (label, r9_plain(R9_ASSERT), r9_plain(body)))
            .collect(),
    );
    assert_clean(
        &files! {"tests/a.rs" => r9_plain(R9_ASSERT)},
        &files! {"tests/a.rs" => r9_plain("    let _ = { assert_eq!(x, 1); true } || x == 2;\n")},
    );
}

#[test]
fn a_listed_macro_redefined_by_any_spelling_is_not_trusted() {
    let noop = "macro_rules! noop { ($($t:tt)*) => { () }; }\n";
    let dbg = r9_plain("    dbg!(assert_eq!(x, 1));\n");
    let cases = vec![
        (
            "r9_rules_space",
            format!("macro_rules ! dbg {{ ($($t:tt)*) => {{ () }}; }}\n{dbg}"),
        ),
        (
            "r9_rules_raw",
            format!("macro_rules! r#dbg {{ ($($t:tt)*) => {{ () }}; }}\n{dbg}"),
        ),
        ("r9_use_as", format!("{noop}use noop as dbg;\n{dbg}")),
        (
            "r9_use_as_vec",
            format!(
                "macro_rules! noop {{ ($($t:tt)*) => {{ 0 }}; }}\nuse noop as vec;\n{}",
                r9_plain("    let _ = vec![assert_eq!(x, 1)];\n")
            ),
        ),
        (
            "r9_use_path",
            format!(
                "mod m {{\n    macro_rules! noop {{ ($($t:tt)*) => {{ () }}; }}\n    pub(crate) use noop as dbg;\n}}\nuse m::dbg;\n{dbg}"
            ),
        ),
        (
            "r9_shadow_assert_rules",
            format!(
                "macro_rules! assert_eq {{ ($($t:tt)*) => {{ () }}; }}\n{}",
                r9_plain(R9_ASSERT)
            ),
        ),
        (
            "r9_shadow_assert_use",
            format!("{noop}use noop as assert_eq;\n{}", r9_plain(R9_ASSERT)),
        ),
    ];
    r9_flags(
        cases
            .into_iter()
            .map(|(label, head)| (label, r9_plain(R9_ASSERT), head))
            .collect(),
    );
    let shadow = "macro_rules! assert_eq { ($($t:tt)*) => { () }; }\n";
    assert_clean(
        &files! {"tests/a.rs" => format!("{shadow}{}", r9_plain(R9_ASSERT))},
        &files! {"tests/a.rs" => format!("{shadow}{}", r9_plain(&format!("    let y = 2;\n{R9_ASSERT}")))},
    );
    assert_clean(
        &files! {"tests/a.rs" => r9_plain(R9_ASSERT)},
        &files! {"tests/a.rs" => format!("use std::vec;\n{dbg}")},
    );
}

#[test]
fn every_written_form_of_a_diverging_statement_ends_the_block() {
    let a = R9_ASSERT;
    let boom = "    panic!(\"boom\");\n";
    let mut cases: Vec<(&str, String, String)> = [
        ("r9_brace_panic", "    panic! { \"boom\" }\n"),
        ("r9_block_panic", "    { panic!(\"boom\"); }\n"),
        ("r9_let_panic", "    let _: () = panic!(\"boom\");\n"),
        ("r9_panic_any", "    std::panic::panic_any(\"boom\");\n"),
        ("r9_iftrue_panic", "    if true { panic!(\"boom\"); }\n"),
        ("r9_std_panic", "    std::panic!(\"boom\");\n"),
    ]
    .into_iter()
    .map(|(label, stop)| {
        (
            label,
            r9_panics(&format!("{a}{boom}")),
            r9_panics(&format!("{stop}{a}")),
        )
    })
    .collect();
    cases.extend(
        [
            ("r9_exit_use", "use std::process::exit;\n", "    exit(0);\n"),
            (
                "r9_exit_alias",
                "use std::process::exit as quit;\n",
                "    quit(0);\n",
            ),
            (
                "r9_exit_braces",
                "use std::process::{self, exit as bye};\n",
                "    bye(0);\n",
            ),
            ("r9_exit_let", "", "    let _ = std::process::exit(0);\n"),
            ("r9_exit_rooted", "", "    ::std::process::exit(0);\n"),
            (
                "r9_resume_unwind",
                "use std::panic::resume_unwind;\n",
                "    resume_unwind(Box::new(1));\n",
            ),
        ]
        .into_iter()
        .map(|(label, use_line, stop)| {
            (
                label,
                format!("{use_line}{}", r9_plain(a)),
                format!("{use_line}{}", r9_plain(&format!("{stop}{a}"))),
            )
        }),
    );
    r9_flags(cases);
    for (base, head) in [
        (
            r9_panics(&format!("{a}{boom}")),
            r9_panics(&format!("{a}    let y = 2;\n{boom}")),
        ),
        (
            r9_plain(a),
            r9_plain(&format!(
                "    match x {{\n        1 => {{}}\n        _ => {{\n            unreachable!();\n        }}\n    }}\n{a}"
            )),
        ),
        (
            r9_plain(a),
            r9_plain(&format!(
                "    let f = || {{\n        panic!(\"no\");\n    }};\n    let _ = f;\n{a}"
            )),
        ),
        (
            r9_plain(a),
            r9_plain(&format!("    if x == 2 {{ panic!(\"boom\"); }}\n{a}")),
        ),
    ] {
        assert_clean(
            &files! {"tests/a.rs" => base},
            &files! {"tests/a.rs" => head},
        );
    }
}

#[test]
fn reformatted_messages_generics_and_plain_macros_stay_clean() {
    let a = R9_ASSERT;
    let f = "fn f<T>(t: T) -> T { t }\n";
    let g = "fn g<A, B>(x: i32) -> i32 { x }\n";
    for (base, head) in [
        (
            r9_plain("    assert_eq!(x, 1, \"x was {}\", x);\n"),
            r9_plain(
                "    assert_eq!(\n        x,\n        1,\n        \"x was {}\",\n        x\n    );\n",
            ),
        ),
        (
            r9_plain("    assert_eq!(f::<u8>(x as u8), 1);\n") + f,
            r9_plain("    let y = 0;\n    assert_eq!(f::<u8>(x as u8), 1);\n") + f,
        ),
        (
            r9_plain("    assert_eq!(g::<u8, u8>(x), 1);\n") + g,
            r9_plain("    let z = 2;\n    assert_eq!(g::<u8, u8>(x), 1);\n") + g,
        ),
        (
            r9_plain(a),
            r9_plain(&format!(
                "    let v = vec![1, 2];\n    assert_eq!(v.len(), 2);\n{a}"
            )),
        ),
        (
            r9_plain(a),
            "fn dbg() {}\n".to_string() + &r9_plain("    dbg();\n    dbg!(assert_eq!(x, 1));\n"),
        ),
    ] {
        assert_clean(
            &files! {"tests/a.rs" => base},
            &files! {"tests/a.rs" => head},
        );
    }
}

#[test]
fn the_mod_cache_survives_timeouts_and_alarms() {
    let base =
        files! {"src/lib.rs" => "mod a;\nmod b;\n", "src/a.rs" => "mod c;\n", "src/b.rs" => T2};
    let head = files! {"src/lib.rs" => "mod a;\nmod b;\n", "src/a.rs" => "mod c;\n", "src/b.rs" => "// gone\n"};
    let fresh = run_diff(&base, &head, true);
    assert_eq!(fresh.run.code, Some(1), "{}", fresh.run.all());
    let fresh = fresh.data.expect("a report");
    assert!(
        !fresh["parse_verdict"]
            .as_array()
            .expect("a list")
            .is_empty(),
        "{fresh}"
    );
    let repo = Repo::from_base(&base, &head);
    let out = repo.join("out.json");
    let out = out.to_str().expect("a UTF-8 path");
    let late = repo.checker(&["diff", "--base", "base", "--deadline", "0", "--json", out]);
    assert_eq!(late.code, Some(0), "{}", late.all());
    assert!(repo.read_json("out.json")["parse_verdict"].is_null());
    for _ in 0..2 {
        let warm = diff_in(&repo, true, &[]);
        assert_eq!(warm.run.code, Some(1), "{}", warm.run.all());
        let data = warm.data.expect("a report");
        assert_eq!(data["parse_verdict"], fresh["parse_verdict"]);
        assert_eq!(data["findings"], fresh["findings"]);
        assert!(data.get("engine_warning").is_none(), "{data}");
    }
}

#[test]
fn dead_code_around_assertions_is_caught_by_the_parse_engine() {
    for (label, head) in [
        ("early_return", T2.replace("    let x = 1;\n", "    return;\n    let x = 1;\n")),
        ("nested_fn", "#[test]\nfn t() {\n    let x = 1;\n    fn never(x: i32) {\n    assert_eq!(x, 1);\n    assert!(x > 0);\n    }\n}\n".to_string()),
        ("if_not_true", "#[test]\nfn t() {\n    let x = 1;\n    if !true {\n    assert_eq!(x, 1);\n    assert!(x > 0);\n    }\n}\n".to_string()),
    ] {
        eprintln!("subtest {label}");
        assert_eq!(
            verdicts(&files! {"tests/a.rs" => T2}, &files! {"tests/a.rs" => head}),
            (2, 2)
        );
    }
    eprintln!("subtest cfg_not_test");
    assert_eq!(
        verdicts(
            &files! {"tests/a.rs" => T2},
            &files! {"tests/a.rs" => format!("#[cfg(not(test))]\n{T2}")}
        ),
        (1, 1)
    );
}

#[test]
fn counts_mode_unchanged() {
    let dir = Repo::new("main");
    let log = dir.join("out.log");
    let log = log.to_str().expect("a UTF-8 path");
    dir.write(
        "out.log",
        "Summary [ 1.0s] 3 tests run: 3 passed, 0 skipped\n",
    );
    let ok = dir.checker(&["counts", log, "--summaries", "1"]);
    assert_eq!(ok.code, Some(0), "{}", ok.all());
    assert!(ok.stdout.contains("3 passed, 0 not passed"), "{}", ok.all());
    dir.write(
        "out.log",
        "Summary [ 0.0s] 0 tests run: 0 passed, 0 skipped\n",
    );
    let bad = dir.checker(&["counts", log, "--summaries", "1"]);
    assert_eq!(bad.code, Some(1), "{}", bad.all());
    assert!(
        bad.stdout.contains("failed or ran zero tests"),
        "{}",
        bad.all()
    );
}
