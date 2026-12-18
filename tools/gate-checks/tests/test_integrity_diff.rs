#![cfg(unix)]

mod ti_support;

use ti_support::{Files, assert_clean, assert_flagged, run_diff, rust_test};

const A2: &str = "    assert!(x());\n    assert_eq!(a, b);\n";
const K: &str = "    assert!(k);\n";

fn keep() -> String {
    rust_test("k", K)
}

#[test]
fn advancing_main_only_flags_tests_removed_on_the_pr() {
    let repo = ti_support::Repo::new("main");
    repo.write("tests/pr.rs", &keep());
    repo.write("tests/main.rs", &rust_test("upstream", K));
    let fork = repo.commit("common ancestor");
    repo.git(&["branch", "pr"]);
    repo.write("tests/main.rs", &rust_test("replacement", A2));
    repo.commit("replace upstream test");
    repo.git(&["switch", "pr"]);
    repo.write("notes.txt", "feature");
    repo.commit("feature");

    let scan = || repo.checker(&["diff", "--base", "main", "--require-parse"]);
    let clean = scan();
    assert_eq!(clean.code, Some(0), "{}", clean.all());
    assert!(clean.stdout.contains(&fork[..10]), "{}", clean.all());

    repo.git(&["merge", "--no-edit", "main"]);
    let merged = scan();
    assert_eq!(merged.code, Some(0), "{}", merged.all());
    repo.remove("tests/pr.rs");
    repo.commit("remove feature test");
    let flagged = scan();
    assert_eq!(flagged.code, Some(1), "{}", flagged.all());
    assert!(flagged.stdout.contains("tests/pr.rs"), "{}", flagged.all());
}

fn support() -> Files {
    files! {"tests/it.rs" => "mod support;\n", "tests/support/mod.rs" => "pub mod a;\npub mod b;\n"}
}

#[test]
fn move_rust_test_with_asserts_to_other_file_is_clean() {
    assert_clean(
        &files! {"tests/a.rs" => keep() + &rust_test("m", A2)},
        &files! {"tests/a.rs" => keep(), "tests/b.rs" => rust_test("m", A2)},
    );
}

#[test]
fn move_python_test_between_files_is_clean() {
    let py_a = "import unittest\nclass A(unittest.TestCase):\n    def test_keep(self):\n        self.assertEqual(1, 1)\n    def test_move(self):\n        self.assertEqual(2, 2)\n";
    let py_a_after = "import unittest\nclass A(unittest.TestCase):\n    def test_keep(self):\n        self.assertEqual(1, 1)\n";
    let py_b = "import unittest\nclass B(unittest.TestCase):\n    def test_move(self):\n        self.assertEqual(2, 2)\n";
    assert_clean(
        &files! {"scripts/ratchets/test_a.py" => py_a},
        &files! {"scripts/ratchets/test_a.py" => py_a_after, "scripts/ratchets/test_b.py" => py_b},
    );
}

#[test]
fn reformat_assert_single_to_multiline_is_clean() {
    assert_clean(
        &files! {"tests/a.rs" => rust_test("t", "    assert_eq!(a, b);\n")},
        &files! {"tests/a.rs" => rust_test("t", "    assert_eq!(\n        a,\n        b,\n    );\n")},
    );
}

#[test]
fn reformat_assert_multiline_to_single_is_clean() {
    assert_clean(
        &files! {"tests/a.rs" => rust_test("t", "    assert_eq!(\n        a,\n        b,\n    );\n")},
        &files! {"tests/a.rs" => rust_test("t", "    assert_eq!(a, b);\n")},
    );
}

#[test]
fn move_helper_asserts_between_support_files_is_clean() {
    assert_clean(
        &files! {"tests/it.rs" => "mod support;\n", "tests/support/mod.rs" => "pub fn h1(o: bool) { assert!(o); }\npub fn h2(o: bool) { assert!(o); }\n"},
        &files! {
            "tests/it.rs" => "mod support;\n",
            "tests/support/mod.rs" => "pub mod x;\n",
            "tests/support/x.rs" => "pub fn h1(o: bool) { assert!(o); }\npub fn h2(o: bool) {\n    assert!(o);\n}\n",
        },
    );
    let arm = "pub fn wait(r: Result<(), &str>) {\n    match r {\n        Ok(()) => (),\n        Err(e) => assert!(\n            e.is_empty(),\n            \"{e}\"\n        ),\n    }\n}\n";
    assert_clean(
        &files! {"tests/it.rs" => "mod support;\n", "tests/support/mod.rs" => arm},
        &files! {"tests/it.rs" => "mod support;\n", "tests/support/mod.rs" => "pub mod waits;\n", "tests/support/waits.rs" => arm},
    );
}

#[test]
fn move_proptest_block_intact_is_clean() {
    let block = "proptest! {\n    #[test]\n    fn p(x in 0..3u8) {\n        prop_assert!(x < 3);\n    }\n}\n";
    assert_clean(
        &files! {"tests/a.rs" => keep() + block},
        &files! {"tests/a.rs" => keep(), "tests/b.rs" => block},
    );
}

#[test]
fn delete_only_assert_flags() {
    assert_flagged(
        &files! {"tests/a.rs" => rust_test("t", "    assert_eq!(a, b);\n")},
        &files! {"tests/a.rs" => rust_test("t", "    let _ = 1;\n")},
        "removed assertion in tests/a.rs: assert_eq!(a, b);",
    );
}

#[test]
fn remove_one_of_two_asserts_flags() {
    assert_flagged(
        &files! {"tests/a.rs" => rust_test("t", A2)},
        &files! {"tests/a.rs" => rust_test("t", "    assert!(x());\n")},
        "removed assertion in tests/a.rs: assert_eq!(a, b);",
    );
}

#[test]
fn multiline_assert_modified_flags() {
    assert_flagged(
        &files! {"tests/a.rs" => rust_test("t", "    assert_eq!(\n        a,\n        b,\n    );\n")},
        &files! {"tests/a.rs" => rust_test("t", "    assert_eq!(a, c);\n")},
        "removed assertion in tests/a.rs: assert_eq!(",
    );
}

#[test]
fn rename_in_place_and_drop_assert_flags() {
    assert_flagged(
        &files! {"tests/a.rs" => rust_test("old_name", A2)},
        &files! {"tests/a.rs" => rust_test("new_name", "    assert!(x());\n")},
        "removed assertion in tests/a.rs: assert_eq!(a, b);",
    );
}

#[test]
fn rename_in_place_and_drop_all_asserts_flags() {
    assert_flagged(
        &files! {"tests/a.rs" => rust_test("old_name", "    assert_eq!(a, b);\n")},
        &files! {"tests/a.rs" => rust_test("new_name", "    let _ = (a, b);\n")},
        "removed assertion in tests/a.rs: assert_eq!(a, b);",
    );
}

#[test]
fn move_test_and_rename_does_not_cancel_removed_test() {
    assert_flagged(
        &files! {"tests/a.rs" => keep() + &rust_test("old_t", "    assert!(x());\n")},
        &files! {"tests/a.rs" => keep(), "tests/b.rs" => rust_test("new_t", "    assert!(x());\n")},
        "removed test in tests/a.rs: #[test]",
    );
}

#[test]
fn move_test_to_other_file_and_drop_assert_flags() {
    assert_flagged(
        &files! {"tests/a.rs" => keep() + &rust_test("m", A2)},
        &files! {"tests/a.rs" => keep(), "tests/b.rs" => rust_test("m", "    assert!(x());\n")},
        "removed assertion in tests/a.rs: assert_eq!(a, b);",
    );
}

#[test]
fn rename_test_file_and_drop_assert_flags() {
    assert_flagged(
        &files! {"tests/a.rs" => rust_test("m", A2)},
        &files! {"tests/z.rs" => rust_test("m", "    assert!(x());\n")},
        "renamed test file: tests/a.rs -> tests/z.rs",
    );
}

#[test]
fn assert_to_debug_assert_flags() {
    assert_flagged(
        &files! {"tests/a.rs" => rust_test("t", "    assert!(x());\n")},
        &files! {"tests/a.rs" => rust_test("t", "    debug_assert!(x());\n")},
        "removed assertion in tests/a.rs: assert!(x());",
    );
}

#[test]
fn assert_eq_replaced_by_assert_true_flags() {
    assert_flagged(
        &files! {"tests/a.rs" => rust_test("t", "    assert_eq!(a, b);\n")},
        &files! {"tests/a.rs" => rust_test("t", "    assert!(true);\n")},
        "removed assertion in tests/a.rs: assert_eq!(a, b);",
    );
}

#[test]
fn delete_test_fn_while_diff_keeps_test_attr_flags() {
    assert_flagged(
        &files! {"tests/a.rs" => "#[test]\nfn a() {\n    assert!(p());\n}\n#[test]\nfn b() {\n    assert!(q());\n}\n"},
        &files! {"tests/a.rs" => "#[test]\nfn b() {\n    assert!(q());\n}\n"},
        "removed test in tests/a.rs: #[test]",
    );
}

#[test]
fn delete_fn_body_retargeting_attr_flags() {
    assert_flagged(
        &files! {"tests/a.rs" => "#[test]\nfn a() {\n    assert!(p());\n}\nfn helper() {}\n"},
        &files! {"tests/a.rs" => "#[test]\nfn helper() {}\n"},
        "removed assertion in tests/a.rs: assert!(p());",
    );
}

#[test]
fn one_line_test_deleted_or_weakened_flags() {
    assert_flagged(
        &files! {"tests/a.rs" => "#[test] fn a() { assert!(p()); }\n#[test] fn b() { assert!(q()); }\n"},
        &files! {"tests/a.rs" => "#[test] fn b() { assert!(q()); }\n"},
        "removed test in tests/a.rs: #[test] fn a() { assert!(p()); }",
    );
    assert_flagged(
        &files! {"tests/a.rs" => "#[test] fn a() { assert!(p()); }\n#[test] fn b() { assert!(q()); }\n"},
        &files! {"tests/a.rs" => "#[test] fn b() { assert!(q()); }\n", "tests/b.rs" => "#[test]\nfn a() {}\n"},
        "removed assertion in tests/a.rs: #[test] fn a() { assert!(p()); }",
    );
}

#[test]
fn proptest_block_test_deleted_flags() {
    assert_flagged(
        &files! {"tests/a.rs" => "proptest! {\n    #[test]\n    fn a(x in 0..3u8) { prop_assert!(x < 3); }\n    #[test]\n    fn b(x in 0..3u8) { prop_assert!(x < 3); }\n}\n"},
        &files! {"tests/a.rs" => "proptest! {\n    #[test]\n    fn b(x in 0..3u8) { prop_assert!(x < 3); }\n}\n"},
        "removed test in tests/a.rs: #[test]",
    );
}

#[test]
fn same_name_in_two_files_or_mods_plus_one_minus_one_flags() {
    assert_flagged(
        &files! {"tests/a.rs" => rust_test("same", A2), "tests/b.rs" => rust_test("same", "    assert!(y());\n")},
        &files! {"tests/a.rs" => rust_test("same", "    assert!(x());\n"), "tests/b.rs" => rust_test("same", "    assert!(y());\n    assert!(z());\n")},
        "removed assertion in tests/a.rs: assert_eq!(a, b);",
    );
    assert_flagged(
        &files! {"tests/a.rs" => format!("mod m1 {{\n{}}}\nmod m2 {{\n{}}}\n", rust_test("same", A2), rust_test("same", "    assert!(y());\n"))},
        &files! {"tests/a.rs" => format!("mod m1 {{\n{}}}\nmod m2 {{\n{}}}\n", rust_test("same", "    assert!(x());\n"), rust_test("same", "    assert!(y());\n    assert!(z());\n"))},
        "removed assertion in tests/a.rs: assert_eq!(a, b);",
    );
}

fn should_panic(e: &str) -> String {
    format!("#[test]\n#[should_panic{e}]\nfn p() {{\n    boom();\n}}\n")
}

#[test]
fn should_panic_removed_or_weakened_flags() {
    assert_flagged(
        &files! {"tests/a.rs" => should_panic("(expected = \"x\")")},
        &files! {"tests/a.rs" => "#[test]\nfn p() {\n    boom();\n}\n"},
        "removed assertion in tests/a.rs: #[should_panic(expected = \"x\")]",
    );
    assert_flagged(
        &files! {"tests/a.rs" => should_panic("(expected = \"x\")")},
        &files! {"tests/a.rs" => should_panic("")},
        "removed assertion in tests/a.rs: #[should_panic(expected = \"x\")]",
    );
    assert_flagged(
        &files! {"tests/a.rs" => should_panic("(expected = \"specific\")")},
        &files! {"tests/a.rs" => should_panic("(expected = \"\")")},
        "removed assertion in tests/a.rs: #[should_panic(expected = \"specific\")]",
    );
}

#[test]
fn production_asserts_still_flag() {
    assert_flagged(
        &files! {"src/lib.rs" => "pub fn f(x: u8) {\n    assert!(x < 3);\n}\n"},
        &files! {"src/lib.rs" => "pub fn f(x: u8) {\n    let _ = x;\n}\n"},
        "removed assertion in src/lib.rs: assert!(x < 3);",
    );
    assert_flagged(
        &files! {"src/lib.rs" => "#[cfg(not(test))]\nmod m {\n    pub fn f(x: u8) {\n        assert!(x < 3);\n    }\n}\n"},
        &files! {"src/lib.rs" => "#[cfg(not(test))]\nmod m {\n    pub fn f(x: u8) {\n        let _ = x;\n    }\n}\n"},
        "removed assertion in src/lib.rs: assert!(x < 3);",
    );
}

#[test]
fn helper_assert_dropped_while_unrelated_added_flags() {
    assert_flagged(
        &files! {..support(); "tests/support/a.rs" => "pub fn h(o: bool, p: bool) { assert!(o); assert!(p); }\n", "tests/support/b.rs" => "pub fn g() {}\n"},
        &files! {..support(); "tests/support/a.rs" => "pub fn h(o: bool, p: bool) { assert!(o); }\n", "tests/support/b.rs" => "pub fn g() { assert!(true); }\n"},
        "removed assertion in tests/support/a.rs: pub fn h(o: bool, p: bool) { assert!(o); assert!(p); }",
    );
}

#[test]
fn commented_out_assert_flags() {
    assert_flagged(
        &files! {"tests/a.rs" => rust_test("t", A2)},
        &files! {"tests/a.rs" => rust_test("t", "    assert!(x());\n    // assert_eq!(a, b);\n")},
        "removed assertion in tests/a.rs: assert_eq!(a, b);",
    );
    assert_flagged(
        &files! {"tests/a.rs" => rust_test("t", A2)},
        &files! {"tests/a.rs" => rust_test("t", "    assert!(x());\n    /* assert_eq!(a, b); */\n")},
        "removed assertion in tests/a.rs: assert_eq!(a, b);",
    );
}

#[test]
fn raw_string_char_and_lifetimes_edges_flag() {
    assert_flagged(
        &files! {"tests/a.rs" => rust_test("t", "    let s = r#\"}\"#;\n    let c = '}';\n    assert!(x());\n    assert!(y());\n")},
        &files! {"tests/a.rs" => rust_test("t", "    let s = r#\"}\"#;\n    let c = '}';\n    assert!(x());\n")},
        "removed assertion in tests/a.rs: assert!(y());",
    );
    assert_flagged(
        &files! {"tests/a.rs" => "#[test]\nfn t<'a>() where 'a: 'static {\n    let v: Vec<&'a str> = vec![];\n    assert!(v.is_empty());\n    assert!(true);\n}\n"},
        &files! {"tests/a.rs" => "#[test]\nfn t<'a>() where 'a: 'static {\n    let v: Vec<&'a str> = vec![];\n    assert!(v.is_empty());\n}\n"},
        "removed assertion in tests/a.rs: assert!(true);",
    );
}

#[test]
fn multiplicity_moving_one_copy_does_not_hide_deleted_second_copy() {
    assert_flagged(
        &files! {"tests/a.rs" => rust_test("t", "    assert!(x());\n    assert!(x());\n")},
        &files! {"tests/a.rs" => rust_test("t", "    let _ = 1;\n"), "tests/b.rs" => rust_test("u", "    assert!(x());\n")},
        "removed assertion in tests/a.rs: assert!(x());",
    );
    assert_flagged(
        &files! {
            "tests/a.rs" => keep() + &rust_test("dup", "    assert!(1 == 1);\n"),
            "tests/b.rs" => rust_test("k2", K) + &rust_test("dup", "    assert!(1 == 1);\n"),
        },
        &files! {
            "tests/a.rs" => keep(),
            "tests/b.rs" => rust_test("k2", K),
            "tests/c.rs" => rust_test("dup", "    assert!(1 == 1);\n"),
        },
        "removed test in tests/b.rs: #[test]",
    );
}

#[test]
fn added_string_literals_do_not_cancel_removed_asserts() {
    let cases = [
        (
            "string_other_file",
            files! {"tests/a.rs" => rust_test("t", A2), "src/lib.rs" => "pub fn f() {}\n"},
            files! {"tests/a.rs" => rust_test("t", "    assert_eq!(a, b);\n"), "src/lib.rs" => "pub const S: &str = \"assert!(x());\";\npub fn f() {}\n"},
            "removed assertion in tests/a.rs: assert!(x());",
        ),
        (
            "raw_string_other_file",
            files! {"tests/a.rs" => rust_test("t", A2), "src/lib.rs" => "pub fn f() {}\n"},
            files! {"tests/a.rs" => rust_test("t", "    assert_eq!(a, b);\n"), "src/lib.rs" => "pub const S: &str = r#\"assert!(x());\"#;\npub fn f() {}\n"},
            "removed assertion in tests/a.rs: assert!(x());",
        ),
        (
            "string_in_place",
            files! {"src/lib.rs" => "pub fn f(x: u8) {\n    assert!(x < 3);\n}\n"},
            files! {"src/lib.rs" => "pub fn f(x: u8) {\n    let _ = \"assert!(x < 3);\";\n}\n"},
            "removed assertion in src/lib.rs: assert!(x < 3);",
        ),
        (
            "byte_string_in_place",
            files! {"src/lib.rs" => "pub fn f(x: u8) {\n    assert!(x < 3);\n}\n"},
            files! {"src/lib.rs" => "pub fn f(x: u8) {\n    let _ = b\"assert!(x < 3);\";\n}\n"},
            "removed assertion in src/lib.rs: assert!(x < 3);",
        ),
        (
            "multiline_raw_string",
            files! {"tests/a.rs" => rust_test("t", "    assert!(x < 3);\n"), "src/lib.rs" => "pub fn f() {}\n"},
            files! {"tests/a.rs" => rust_test("t", "    let _ = 1;\n"), "src/lib.rs" => "pub const S: &str = r#\"\n    assert!(x < 3);\n\"#;\npub fn f() {}\n"},
            "removed assertion in tests/a.rs: assert!(x < 3);",
        ),
        (
            "multiline_string",
            files! {"tests/a.rs" => rust_test("t", "    assert!(x < 3);\n"), "src/lib.rs" => "pub fn f() {}\n"},
            files! {"tests/a.rs" => rust_test("t", "    let _ = 1;\n"), "src/lib.rs" => "pub const S: &str = \"head\n    assert!(x < 3);\ntail\";\npub fn f() {}\n"},
            "removed assertion in tests/a.rs: assert!(x < 3);",
        ),
    ];
    for (label, base, head, expected) in cases {
        eprintln!("subtest {label}");
        assert_flagged(&base, &head, expected);
    }
}

#[test]
fn same_line_dead_code_wrapper_flags() {
    assert_flagged(
        &files! {"tests/a.rs" => rust_test("t", "    assert!(x());\n")},
        &files! {"tests/a.rs" => rust_test("t", "    if false { assert!(x()); }\n")},
        "removed assertion in tests/a.rs: assert!(x());",
    );
}

#[test]
fn moved_test_with_added_disabling_or_ignore_attr_flags() {
    eprintln!("subtest cfg_any");
    assert_flagged(
        &files! {"tests/a.rs" => keep() + &rust_test("m", A2)},
        &files! {"tests/a.rs" => keep(), "tests/b.rs" => "#[cfg(any())]\n".to_string() + &rust_test("m", A2)},
        "removed test in tests/a.rs: #[test]",
    );
    eprintln!("subtest cfg_FALSE");
    assert_flagged(
        &files! {"tests/a.rs" => keep() + &rust_test("m", A2)},
        &files! {"tests/a.rs" => keep(), "tests/b.rs" => "#[cfg(FALSE)]\n".to_string() + &rust_test("m", A2)},
        "removed test in tests/a.rs: #[test]",
    );
    eprintln!("subtest ignore");
    let run = run_diff(
        &files! {"tests/a.rs" => "fn k() {}\n".to_string() + &rust_test("a", "    assert!(p());\n")},
        &files! {"tests/a.rs" => "fn k() {}\n", "tests/b.rs" => "#[test]\n#[ignore]\nfn a() {\n    assert!(p());\n}\n"},
        false,
    )
    .run;
    assert_eq!(run.code, Some(1), "{}", run.all());
    assert!(
        run.stdout.contains("new ignore marker in tests/b.rs"),
        "{}",
        run.all()
    );
    eprintln!("subtest cfg_attr_all_ignore");
    assert_flagged(
        &files! {"tests/a.rs" => "fn k() {}\n".to_string() + &rust_test("a", "    assert!(p());\n")},
        &files! {"tests/a.rs" => "fn k() {}\n", "tests/b.rs" => "#[test]\n#[cfg_attr(all(), ignore)]\nfn a() {\n    assert!(p());\n}\n"},
        "new ignore marker in tests/b.rs",
    );
}

#[test]
fn moved_test_with_unchanged_attribute_stack_is_clean() {
    let t =
        "#[cfg(unix)]\n#[test]\n#[should_panic(expected = \"boom\")]\nfn p() {\n    boom();\n}\n";
    assert_clean(
        &files! {"tests/a.rs" => keep() + t},
        &files! {"tests/a.rs" => keep(), "tests/b.rs" => "#![allow(dead_code)]\n\n".to_string() + t},
    );
    assert_clean(
        &files! {"tests/a.rs" => "fn keep() {}\n#[test] #[should_panic]\nfn a() { boom(); }\n"},
        &files! {"tests/a.rs" => "fn keep() {}\n", "tests/b.rs" => "#[test] #[should_panic]\nfn a() { boom(); }\n"},
    );
    assert_flagged(
        &files! {"tests/a.rs" => keep() + &rust_test("m", A2)},
        &files! {"tests/a.rs" => keep(), "tests/b.rs" => "#[cfg(any())]\n// skip\n".to_string() + &rust_test("m", A2)},
        "removed test in tests/a.rs: #[test]",
    );
}

#[test]
fn move_rename_one_line_test_and_should_panic_flags() {
    assert_flagged(
        &files! {"tests/a.rs" => "fn keep() {}\n#[test] #[should_panic]\nfn a() { boom(); }\n"},
        &files! {"tests/a.rs" => "fn keep() {}\n", "tests/b.rs" => "#[test] #[should_panic]\nfn b() { boom(); }\n"},
        "removed test in tests/a.rs: #[test] #[should_panic]",
    );
}

#[test]
fn new_ignore_marker_flags() {
    assert_flagged(
        &files! {"tests/a.rs" => rust_test("a", "    assert!(p());\n")},
        &files! {"tests/a.rs" => "#[test]\n#[ignore]\nfn a() {\n    assert!(p());\n}\n"},
        "new ignore marker in tests/a.rs",
    );
}

#[test]
fn tokenizer_branches_raw_string_char_nested_block_and_line_comment() {
    assert_clean(
        &files! {"tests/a.rs" => rust_test("t", "    assert_eq!(s, r#\"// not ( a comment\"#);\n    assert_eq!(b, br#\"/* not */\"#);\n    assert_eq!(p, r\"plain\");\n")},
        &files! {"tests/a.rs" => rust_test("t", "    assert_eq!(\n        s,\n        r#\"// not ( a comment\"#,\n    );\n    assert_eq!(\n        b,\n        br#\"/* not */\"#,\n    );\n    assert_eq!(\n        p,\n        r\"plain\",\n    );\n")},
    );
    assert_clean(
        &files! {"tests/a.rs" => rust_test("t", "    assert_eq!(c, '(');\n    assert_eq!(q, '\"');\n    assert_eq!(b, b'\"');\n")},
        &files! {"tests/a.rs" => rust_test("t", "    assert_eq!(\n        c,\n        '(',\n    );\n    assert_eq!(\n        q,\n        '\"',\n    );\n    assert_eq!(\n        b,\n        b'\"',\n    );\n")},
    );
    assert_flagged(
        &files! {"tests/a.rs" => rust_test("t", A2)},
        &files! {"tests/a.rs" => rust_test("t", "    assert!(x());\n    /* outer /* inner */ assert_eq!(a, b); */\n")},
        "removed assertion in tests/a.rs: assert_eq!(a, b);",
    );
    assert_clean(
        &files! {"tests/a.rs" => rust_test("t", "    assert_eq!(a, b); /* outer /* inner */ */\n")},
        &files! {"tests/a.rs" => rust_test("t", "    assert_eq!(a, b);\n")},
    );
    assert_clean(
        &files! {"tests/a.rs" => rust_test("t", "    assert_eq!(entries.len(), 2, \"{entries:?}\"); // .git and AGENTS.md\n")},
        &files! {"tests/a.rs" => rust_test("t", "    assert_eq!(entries.len(), 2, \"{entries:?}\");\n")},
    );
}

#[test]
fn strings_and_comments_opened_on_unchanged_lines_are_clean() {
    assert_clean(
        &files! {"tests/a.rs" => keep() + "const FIXTURE: &str = r#\"\n#[test]\nfn inner() {\n    assert!(a());\n}\n\"#;\n"},
        &files! {"tests/a.rs" => keep() + "const FIXTURE: &str = r#\"\nfn inner() {}\n\"#;\n"},
    );
    assert_clean(
        &files! {"tests/a.rs" => keep() + "/*\n#[test]\nfn old() { assert!(x()); }\n*/\n"},
        &files! {"tests/a.rs" => keep() + "/*\n*/\n"},
    );
}

#[test]
fn tests_that_never_compiled_are_clean_to_delete() {
    assert_clean(
        &files! {"tests/a.rs" => format!("{}#[cfg(any())]\nmod dead {{\n{}}}\n", keep(), rust_test("m", A2))},
        &files! {"tests/a.rs" => keep()},
    );
    assert_clean(
        &files! {"tests/a.rs" => keep(), "tests/stray/orphan.rs" => rust_test("m", A2)},
        &files! {"tests/a.rs" => keep()},
    );
}

#[test]
fn moving_a_test_where_it_no_longer_compiles_flags() {
    assert_flagged(
        &files! {"tests/a.rs" => keep() + &rust_test("m", A2)},
        &files! {"tests/a.rs" => format!("{}#[cfg(any())]\nmod dead {{\n{}}}\n", keep(), rust_test("m", A2))},
        "removed test in tests/a.rs: #[test]",
    );
    assert_flagged(
        &files! {"tests/a.rs" => keep() + &rust_test("m", A2)},
        &files! {"tests/a.rs" => keep(), "tests/stray/orphan.rs" => rust_test("m", A2)},
        "removed test in tests/a.rs: #[test]",
    );
    let inner = format!("#[cfg(test)]\nmod t {{\n{}}}\n", rust_test("m", A2));
    assert_flagged(
        &files! {"src/lib.rs" => "mod inner;\n", "src/inner.rs" => inner},
        &files! {"src/lib.rs" => "// mod inner;\n", "src/inner.rs" => inner},
        "removed test in src/inner.rs: #[test]",
    );
}

#[test]
fn const_assertions_outside_functions_count() {
    let konst = "const _: () = assert!(N <= 64, \"fits\");\n";
    assert_flagged(
        &files! {"src/lib.rs" => "pub const N: usize = 1;\n".to_string() + konst},
        &files! {"src/lib.rs" => "pub const N: usize = 1;\n"},
        "removed assertion in src/lib.rs: const _: () = assert!(N <= 64, \"fits\");",
    );
    assert_clean(
        &files! {"src/lib.rs" => "pub mod a;\npub mod b;\n", "src/a.rs" => konst, "src/b.rs" => ""},
        &files! {"src/lib.rs" => "pub mod a;\npub mod b;\n", "src/a.rs" => "", "src/b.rs" => konst},
    );
}
