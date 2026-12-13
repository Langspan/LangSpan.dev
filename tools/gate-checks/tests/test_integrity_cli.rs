#![cfg(unix)]

mod ti_support;

use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use ti_support::{Repo, Run};

struct Fixture {
    repo: Repo,
    base: String,
}

impl Fixture {
    fn new() -> Fixture {
        let repo = Repo::new("trunk");
        repo.write(
            "src/lib.rs",
            "#[test]\nfn keeps_check() {\n    assert_eq!(1, 1);\n}\n",
        );
        repo.write("tests/deleted.rs", "#[test]\nfn gone() {}\n");
        repo.write("tests/renamed.rs", "#[test]\nfn moved() {}\n");
        repo.write("tests/golden/sample.txt", "before\n");
        repo.write(".github/workflows/ci.yml", "name: CI\n");
        let base = repo.commit("base");
        Fixture { repo, base }
    }

    fn path(&self, rel: &str) -> String {
        self.repo
            .join(rel)
            .to_str()
            .expect("a UTF-8 path")
            .to_string()
    }

    fn run(&self, args: &[&str]) -> Run {
        self.repo.checker(args)
    }

    fn run_env(&self, args: &[&str], env: &[(&str, &str)]) -> Run {
        self.repo.checker_env(args, env)
    }

    fn json(&self, rel: &str) -> Value {
        self.repo.read_json(rel)
    }
}

fn kind_paths(data: &Value) -> BTreeSet<(String, String)> {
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

fn no_traceback(run: &Run) {
    assert!(!run.stderr.contains("Traceback"), "{}", run.all());
    assert!(!run.stderr.contains("panicked"), "{}", run.all());
}

#[test]
fn invalid_diff_arguments_exit_two_without_traceback() {
    let fx = Fixture::new();
    for bad in [
        &["diff", "--json"][..],
        &["diff", "--base"],
        &["diff", "--unknown"],
        &["diff", "--engine"],
        &["diff", "--engine", "regex"],
        &["diff", "--deadline", "soon"],
        &["diff", "--deadline", "-1"],
    ] {
        let run = fx.run(bad);
        assert_eq!(run.code, Some(2), "{bad:?}: {}", run.all());
        no_traceback(&run);
    }
}

#[test]
fn the_retired_text_engine_is_refused() {
    let fx = Fixture::new();
    fx.repo.write("src/lib.rs", "fn keeps_check() {}\n");
    fx.repo.commit("remove test and assertion");
    for extra in [
        &["--engine", "text"][..],
        &["--engine", "text", "--require-parse"],
    ] {
        let mut args = vec!["diff", "--base", &fx.base];
        args.extend(extra);
        let run = fx.run(&args);
        assert_eq!(run.code, Some(2), "{extra:?}: {}", run.all());
        assert_eq!(run.stdout, "");
        assert!(
            run.stderr.contains("the text engine was retired"),
            "{}",
            run.all()
        );
        no_traceback(&run);
    }
}

#[test]
fn a_base_that_does_not_resolve_writes_no_report_and_fails() {
    let fx = Fixture::new();
    fx.repo.write(".github/workflows/ci.yml", "name: Changed\n");
    fx.repo.commit("touch workflow");
    let out = fx.path("error.json");
    let run = fx.run(&[
        "diff",
        "--base",
        "refs/does-not-exist",
        "--deadline",
        "60",
        "--json",
        &out,
    ]);
    assert_ne!(run.code, Some(0), "{}", run.all());
    assert!(!fx.repo.join("error.json").exists(), "{}", run.all());
    assert!(!run.stderr.trim().is_empty(), "{}", run.all());
}

#[test]
fn land_tier1_never_requires_the_parse_engine() {
    let tier1 = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/cmd/tier1.rs");
    let source = std::fs::read_to_string(&tier1).expect("read src/cmd/tier1.rs");
    assert!(source.contains("\"test-integrity\".to_owned(),\n        \"diff\".to_owned(),"));
    assert!(!source.contains("--require-parse"));
    assert!(!source.contains("--engine"));
    assert!(!source.contains("test-integrity.py"));
}

#[test]
fn an_explicit_deadline_is_accepted_and_changes_nothing_when_it_is_long_enough() {
    let fx = Fixture::new();
    fx.repo.write("src/lib.rs", "fn keeps_check() {}\n");
    fx.repo.commit("remove test and assertion");
    let plain = fx.run(&["diff", "--base", &fx.base]);
    let long = fx.run(&["diff", "--base", &fx.base, "--deadline", "60"]);
    let decimal = fx.run(&["diff", "--base", &fx.base, "--deadline", "60.5"]);
    assert_eq!(plain.code, Some(1), "{}", plain.all());
    assert!(
        plain.stdout.ends_with("test-integrity: engine: parse\n"),
        "{}",
        plain.all()
    );
    for other in [&long, &decimal] {
        assert_eq!(other.code, Some(1), "{}", other.all());
        assert_eq!(other.stdout, plain.stdout);
    }
}

fn two_commits(fx: &Fixture) -> (String, String) {
    fx.repo
        .write("src/lib.rs", "#[test]\nfn keeps_check() {\n}\n");
    let dropped = fx.repo.commit("drop an assertion");
    fx.repo.write("src/more.rs", "pub fn more() {}\n");
    let added = fx.repo.commit("add a file");
    (dropped, added)
}

fn sample_labels(fx: &Fixture, content: &str) -> Run {
    fx.repo.write("labels.txt", content);
    let out = fx.path("sample.json");
    let labels = fx.path("labels.txt");
    fx.run(&[
        "sample",
        &out,
        "--count",
        "5",
        "--rev",
        "HEAD",
        "--deadline",
        "60",
        "--labels",
        &labels,
    ])
}

#[test]
fn sample_labels_load_with_or_without_the_retired_third_column() {
    let fx = Fixture::new();
    let (dropped, added) = two_commits(&fx);
    for (content, expected) in [
        (
            format!("{}\tnoise\n# comment\n{}\tgenuine\tnoise\n", &dropped[..8], &added[..8]),
            ("noise", "genuine"),
        ),
        (
            json!({&dropped[..8]: "benign", &added[..8]: {"label": "noise", "text_only": "genuine"}})
                .to_string(),
            ("benign", "noise"),
        ),
    ] {
        let run = sample_labels(&fx, &content);
        assert_eq!(run.code, Some(0), "{content}: {}", run.all());
        let data = fx.json("sample.json");
        let labels: BTreeMap<&str, &str> = data["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|row| {
                (
                    row["subject"].as_str().expect("a subject"),
                    row["label"].as_str().expect("a label"),
                )
            })
            .collect();
        assert_eq!(
            labels,
            BTreeMap::from([("drop an assertion", expected.0), ("add a file", expected.1)]),
            "{content}"
        );
    }
    for bad in [
        format!("{}\tmaybe\n", &dropped[..8]),
        format!("{}\n", &dropped[..8]),
        json!({&dropped[..8]: {"text_only": "noise"}}).to_string(),
    ] {
        let run = sample_labels(&fx, &bad);
        assert_eq!(run.code, Some(2), "{bad}: {}", run.all());
        assert!(
            run.stderr.contains("cannot read the labels"),
            "{bad}: {}",
            run.all()
        );
    }
}

#[test]
fn fence_escapes_backtick_runs_in_findings() {
    let fx = Fixture::new();
    fx.repo.write(
        "plain.txt",
        "test-integrity: removed test in src/lib.rs: #[test]\n",
    );
    let plain = fx.run(&["fence", &fx.path("plain.txt")]);
    assert_eq!(plain.code, Some(0), "{}", plain.all());
    assert!(plain.stdout.starts_with("```text\n"), "{}", plain.stdout);
    assert!(plain.stdout.ends_with("\n```\n"), "{}", plain.stdout);
    assert!(plain.stdout.contains("#[test]"), "{}", plain.stdout);
    assert_eq!(
        plain.stdout,
        "```text\ntest-integrity: removed test in src/lib.rs: #[test]\n```\n"
    );

    let body = "test-integrity: removed assertion in src/lib.rs: assert_eq!(s, \"```\");\ntest-integrity: removed assertion in src/lib.rs: assert_eq!(t, \"````\");\n";
    fx.repo.write("tricky.txt", body);
    let tricky = fx.run(&["fence", &fx.path("tricky.txt")]);
    assert_eq!(tricky.code, Some(0), "{}", tricky.all());
    let lines: Vec<&str> = tricky.stdout.lines().collect();
    assert_eq!(lines[0], "`````text", "{}", tricky.stdout);
    assert_eq!(*lines.last().expect("a line"), "`````", "{}", tricky.stdout);
    assert_eq!(lines[1..lines.len() - 1].join("\n") + "\n", body);
}

fn review(state: &str, commit: &str, association: Option<&str>, login: &str, kind: &str) -> Value {
    let mut review = json!({
        "state": state,
        "commit_id": commit,
        "user": {"login": login, "type": kind},
    });
    if let Some(association) = association {
        review["author_association"] = json!(association);
    }
    review
}

fn approval_with_golden_findings(user: Value) -> (String, Run) {
    let repo = Repo::new("trunk");
    repo.write(
        ".langspan/promotion.json",
        r#"{"workflow":"check.yml","hosted_policy":["tools/gate-checks"]}"#,
    );
    repo.write("tests/golden/x.txt", "before\n");
    let base = repo.commit("base");
    repo.write("tests/golden/x.txt", "after\n");
    let head = repo.commit("update golden file");
    let findings = json!({
        "base": base, "head": head, "findings": [
            {"kind":"changed_golden_file", "path":"tests/golden/x.txt", "detail":"modified"}
        ]
    });
    repo.write("findings.json", &findings.to_string());
    let reviews = json!([{
        "commit_id": head, "state": "APPROVED", "author_association": "COLLABORATOR", "user": user
    }]);
    repo.write("reviews.json", &reviews.to_string());
    let run = repo.checker_env(
        &[
            "approval",
            "--head-sha",
            &head,
            "--author",
            "alice",
            "--reviews-json",
            "reviews.json",
            "--findings-json",
            "findings.json",
        ],
        &[(
            "LANGSPAN_GATE_CHECKS_POLICY",
            repo.path().to_str().expect("policy root"),
        )],
    );
    (head, run)
}

#[test]
fn golden_findings_preserve_human_approval_output() {
    let (head, run) = approval_with_golden_findings(json!({"type":"User", "login":"bob"}));
    assert_eq!(run.code, Some(0), "{}", run.all());
    assert_eq!(
        run.stdout,
        format!("test-integrity: approved on {} by bob\n", &head[..10])
    );
}

#[test]
fn golden_findings_refuse_bot_with_unlisted_id_on_shipped_allowlist() {
    let (_, run) = approval_with_golden_findings(
        json!({"type":"Bot", "login":"langspan-reviewer[bot]", "id":4242}),
    );
    assert_eq!(run.code, Some(1), "{}", run.all());
}

#[test]
fn golden_findings_accept_shipped_reviewer_app() {
    let (head, run) = approval_with_golden_findings(
        json!({"type":"Bot", "login":"langspan-reviewer[bot]", "id":368378232}),
    );
    assert_eq!(run.code, Some(0), "{}", run.all());
    assert_eq!(
        run.stdout,
        format!(
            "test-integrity: approved on {} by langspan-reviewer[bot] (reviewer app; modified golden-file findings only)\n",
            &head[..10]
        )
    );
}

fn approval(fx: &Fixture, head: &str, reviews: Value) -> Run {
    fx.repo.write("reviews.json", &reviews.to_string());
    fx.run(&[
        "approval",
        "--head-sha",
        head,
        "--author",
        "alice",
        "--reviews-json",
        &fx.path("reviews.json"),
    ])
}

#[test]
fn approval_requires_human_non_author_approved_review_on_current_head() {
    let fx = Fixture::new();
    let head = "a".repeat(40);
    let other = "b".repeat(40);
    let h = head.as_str();
    for reviews in [
        json!([]),
        json!([review("APPROVED", h, Some("OWNER"), "bot-reviewer", "Bot")]),
        json!([review("APPROVED", h, Some("OWNER"), "Alice", "User")]),
        json!([review(
            "APPROVED",
            &other,
            Some("COLLABORATOR"),
            "bob",
            "User"
        )]),
        json!([review("DISMISSED", h, Some("COLLABORATOR"), "bob", "User")]),
        json!([
            review("APPROVED", h, Some("COLLABORATOR"), "bob", "User"),
            review("CHANGES_REQUESTED", h, Some("COLLABORATOR"), "bob", "User"),
        ]),
    ] {
        let run = approval(&fx, h, reviews.clone());
        assert_eq!(run.code, Some(1), "{reviews}: {}", run.all());
    }

    let ok = approval(
        &fx,
        h,
        json!([
            review("APPROVED", h, Some("COLLABORATOR"), "bob", "User"),
            review("COMMENTED", h, Some("COLLABORATOR"), "bob", "User"),
        ]),
    );
    assert_eq!(ok.code, Some(0), "{}", ok.all());
    assert!(ok.stdout.contains("bob"), "{}", ok.all());

    let reapproved = approval(
        &fx,
        h,
        json!([
            review("DISMISSED", h, Some("MEMBER"), "bob", "User"),
            review("APPROVED", h, Some("MEMBER"), "bob", "User"),
        ]),
    );
    assert_eq!(reapproved.code, Some(0), "{}", reapproved.all());

    let paginated = approval(
        &fx,
        h,
        json!([
            [review("COMMENTED", h, Some("OWNER"), "carol", "User")],
            [review("APPROVED", h, Some("OWNER"), "dave", "User")],
        ]),
    );
    assert_eq!(paginated.code, Some(0), "{}", paginated.all());
    assert!(paginated.stdout.contains("dave"), "{}", paginated.all());

    let bad = fx.run(&["approval", "--head-sha", h]);
    assert_eq!(bad.code, Some(2), "{}", bad.all());
    no_traceback(&bad);
}

#[test]
fn approval_requires_collaborator_author_association() {
    let fx = Fixture::new();
    let head = "c".repeat(40);
    let h = head.as_str();
    for rejected in [
        Some("NONE"),
        Some("CONTRIBUTOR"),
        Some("FIRST_TIME_CONTRIBUTOR"),
        Some(""),
        None,
    ] {
        let run = approval(
            &fx,
            h,
            json!([review("APPROVED", h, rejected, "outsider", "User")]),
        );
        assert_eq!(run.code, Some(1), "{rejected:?}: {}", run.all());
    }
    for accepted in ["COLLABORATOR", "MEMBER", "OWNER"] {
        let run = approval(
            &fx,
            h,
            json!([review("APPROVED", h, Some(accepted), "reviewer", "User")]),
        );
        assert_eq!(run.code, Some(0), "{accepted}: {}", run.all());
        assert!(run.stdout.contains("reviewer"), "{}", run.all());
        let as_author = approval(
            &fx,
            h,
            json!([review("APPROVED", h, Some(accepted), "alice", "User")]),
        );
        assert_eq!(as_author.code, Some(1), "{}", as_author.all());
        let as_bot = approval(
            &fx,
            h,
            json!([review("APPROVED", h, Some(accepted), "helper[bot]", "User")]),
        );
        assert_eq!(as_bot.code, Some(1), "{}", as_bot.all());
    }
}

#[test]
fn merge_group_pr_parses_queue_head_ref() {
    let fx = Fixture::new();
    for (head_ref, expected) in [
        ("refs/heads/gh-readonly-queue/main/pr-42-deadbeef1234", "42"),
        (
            "gh-readonly-queue/release/1.0/pr-999-0123456789abcdef",
            "999",
        ),
    ] {
        let run = fx.run(&["merge-group-pr", head_ref]);
        assert_eq!(run.code, Some(0), "{}", run.all());
        assert_eq!(run.stdout.trim(), expected);
    }
    for bad in [
        "refs/heads/main",
        "refs/heads/gh-readonly-queue/main/not-a-pr",
        "",
    ] {
        let run = fx.run(&["merge-group-pr", bad]);
        assert_eq!(run.code, Some(1), "{bad:?}: {}", run.all());
    }
}

#[test]
fn merge_group_pr_rejects_multi_pr_group() {
    let fx = Fixture::new();
    fx.repo.write("src/pr1.rs", "pub fn one() {}\n");
    let one_pr = fx.repo.commit("pr 42");
    fx.repo.write("src/pr2.rs", "pub fn two() {}\n");
    let two_prs = fx.repo.commit("pr 43");
    let queue = |n: &str| format!("refs/heads/gh-readonly-queue/main/pr-{n}-deadbeef1234");

    let ok = fx.run(&[
        "merge-group-pr",
        &queue("42"),
        "--base",
        &fx.base,
        "--head",
        &one_pr,
    ]);
    assert_eq!(ok.code, Some(0), "{}", ok.all());
    assert_eq!(ok.stdout.trim(), "42");

    let multi = fx.run(&[
        "merge-group-pr",
        &queue("43"),
        "--base",
        &fx.base,
        "--head",
        &two_prs,
    ]);
    assert_eq!(multi.code, Some(1), "{}", multi.all());
    assert!(multi.stderr.contains('2'), "{}", multi.all());
    assert!(multi.stderr.contains("single-PR"), "{}", multi.all());

    let empty = fx.run(&[
        "merge-group-pr",
        &queue("42"),
        "--base",
        &fx.base,
        "--head",
        &fx.base,
    ]);
    assert_eq!(empty.code, Some(1), "{}", empty.all());

    fx.repo.git(&["checkout", "-qb", "feature", &fx.base]);
    fx.repo.write("src/f1.rs", "pub fn a() {}\n");
    fx.repo.commit("feature commit 1");
    fx.repo.write("src/f2.rs", "pub fn b() {}\n");
    fx.repo.commit("feature commit 2");
    fx.repo.git(&["checkout", "-q", &fx.base]);
    fx.repo
        .git(&["merge", "--no-ff", "-qm", "Merge PR #44", "feature"]);
    let merge = fx.repo.git(&["rev-parse", "HEAD"]);
    let merged = fx.run(&[
        "merge-group-pr",
        &queue("44"),
        "--base",
        &fx.base,
        "--head",
        &merge,
    ]);
    assert_eq!(merged.code, Some(0), "{}", merged.all());
    assert_eq!(merged.stdout.trim(), "44");

    let bad = fx.run(&["merge-group-pr", &queue("42"), "--base"]);
    assert_eq!(bad.code, Some(2), "{}", bad.all());
    no_traceback(&bad);
}

#[test]
fn clean_diff_writes_empty_json_and_exits_zero() {
    let fx = Fixture::new();
    fx.repo
        .write("src/other.rs", "pub fn ok() -> usize { 1 }\n");
    fx.repo.write("tests/golden/added.txt", "new golden\n");
    let head = fx.repo.commit("non-weakening addition");
    let out = fx.path("findings.json");
    let plain = fx.run(&["diff", "--base", &fx.base]);
    let with_json = fx.run(&["diff", "--base", &fx.base, "--json", &out]);
    assert_eq!(plain.code, Some(0), "{}", plain.all());
    assert_eq!(with_json.code, Some(0), "{}", with_json.all());
    assert_eq!(with_json.stdout, plain.stdout);
    assert!(
        with_json.stdout.contains(&format!(
            "test-integrity: no test, assertion, golden file or test selection removed or weakened since {}",
            &fx.base[..10]
        )),
        "{}",
        with_json.all()
    );
    assert_eq!(
        fx.json("findings.json"),
        json!({"base": fx.base, "head": head, "findings": [], "engine": "parse", "parse_verdict": [], "renamed_tests": []})
    );
}

#[test]
fn flagged_diff_writes_structured_json_and_keeps_text_and_exit_one() {
    let fx = Fixture::new();
    fx.repo.remove("tests/deleted.rs");
    fx.repo.git(&["mv", "tests/renamed.rs", "tests/moved.rs"]);
    fx.repo.write("tests/golden/sample.txt", "after\n");
    fx.repo.write(".github/workflows/ci.yml", "name: Changed\n");
    fx.repo.write(
        "src/lib.rs",
        "#[ignore = \"later\"]\nfn keeps_check() {\n}\n",
    );
    let head = fx.repo.commit("flag every finding kind");
    let out = fx.path("findings.json");
    let plain = fx.run(&["diff", "--base", &fx.base]);
    let with_json = fx.run(&["diff", "--json", &out, "--base", &fx.base]);
    assert_eq!(plain.code, Some(1), "{}", plain.all());
    assert_eq!(with_json.code, Some(1), "{}", with_json.all());
    assert_eq!(with_json.stdout, plain.stdout);

    let data = fx.json("findings.json");
    assert_eq!(data["base"], json!(fx.base));
    assert_eq!(data["head"], json!(head));
    assert_eq!(data["engine"], json!("parse"));
    assert_eq!(data["parse_verdict"], data["findings"]);
    let findings = data["findings"].as_array().expect("findings");
    let by_kind_path: BTreeMap<(String, String), &Value> = findings
        .iter()
        .map(|item| {
            (
                (
                    item["kind"].as_str().expect("kind").to_string(),
                    item["path"].as_str().expect("path").to_string(),
                ),
                item,
            )
        })
        .collect();
    let kinds: BTreeSet<&str> = findings
        .iter()
        .map(|item| item["kind"].as_str().expect("kind"))
        .collect();
    assert_eq!(
        kinds,
        BTreeSet::from([
            "deleted_test_file",
            "renamed_test_file",
            "changed_golden_file",
            "changed_ci_or_selection",
            "removed_test",
            "removed_assertion",
            "new_ignore_marker",
        ])
    );
    let get = |kind: &str, path: &str| {
        by_kind_path
            .get(&(kind.to_string(), path.to_string()))
            .unwrap_or_else(|| panic!("no {kind} for {path}: {data}"))
    };
    get("deleted_test_file", "tests/deleted.rs");
    assert_eq!(
        get("renamed_test_file", "tests/renamed.rs")["detail"],
        json!("tests/renamed.rs -> tests/moved.rs")
    );
    get("changed_golden_file", "tests/golden/sample.txt");
    get("changed_ci_or_selection", ".github/workflows/ci.yml");
    assert_eq!(
        get("removed_test", "src/lib.rs")["detail"],
        json!("#[test]")
    );
    assert_eq!(
        get("removed_assertion", "src/lib.rs")["detail"],
        json!("assert_eq!(1, 1);")
    );
    assert!(
        get("new_ignore_marker", "src/lib.rs")["detail"]
            .as_str()
            .expect("detail")
            .contains("#[ignore")
    );
    for item in findings {
        let keys: BTreeSet<&str> = item
            .as_object()
            .expect("an object")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, BTreeSet::from(["kind", "path", "detail"]));
        assert!(
            !item["detail"].as_str().expect("detail").is_empty(),
            "empty detail for {item}"
        );
    }
}

#[test]
fn the_tier1_invocation_reports_findings_as_json() {
    let fx = Fixture::new();
    fx.repo.write(".github/workflows/ci.yml", "name: Changed\n");
    let head = fx.repo.commit("touch workflow");
    let out = fx.path("findings.json");
    let run = fx.run(&[
        "diff",
        "--base",
        &fx.base,
        "--deadline",
        "60",
        "--json",
        &out,
    ]);
    assert_eq!(run.code, Some(1), "{}", run.all());
    let data = fx.json("findings.json");
    assert_eq!(data["base"], json!(fx.base));
    assert_eq!(data["head"], json!(head));
    let findings = data["findings"].as_array().expect("findings");
    assert_eq!(findings.len(), 1, "{data}");
    assert_eq!(findings[0]["kind"], json!("changed_ci_or_selection"));
    assert_eq!(data["engine"], json!("parse"));
    assert_eq!(data["parse_verdict"], data["findings"]);
    assert_eq!(data["renamed_tests"], json!([]));
}

#[test]
fn gitattributes_binary_and_minus_diff_cannot_evade_removed_test_or_assertion() {
    for (rel_attr, content) in [
        (".gitattributes", "*.rs binary\n"),
        ("src/.gitattributes", "*.rs -diff\n"),
    ] {
        let fx = Fixture::new();
        fx.repo.write(rel_attr, content);
        fx.repo.write("src/lib.rs", "fn keeps_check() {}\n");
        fx.repo.commit(&format!("evade with {rel_attr}"));
        let out = fx.path("evasion.json");
        let run = fx.run(&["diff", "--base", &fx.base, "--json", &out]);
        assert_eq!(run.code, Some(1), "{rel_attr}: {}", run.all());
        let found = kind_paths(&fx.json("evasion.json"));
        for expected in [
            ("changed_ci_or_selection", rel_attr),
            ("removed_test", "src/lib.rs"),
            ("removed_assertion", "src/lib.rs"),
        ] {
            assert!(
                found.contains(&(expected.0.to_string(), expected.1.to_string())),
                "{rel_attr}: {expected:?} not in {found:?}"
            );
        }
    }
}

#[test]
fn non_ascii_quoted_path_flags_removed_test_and_assertion() {
    let fx = Fixture::new();
    let rel = "tests/na\u{ef}ve.rs";
    fx.repo
        .write(rel, "#[test]\nfn unicode_case() {\n    assert!(true);\n}\n");
    let base = fx.repo.commit("add non-ascii test file");
    fx.repo.write(rel, "fn unicode_case() {}\n");
    fx.repo
        .commit("remove test and assertion in non-ascii file");
    let out = fx.path("unicode-findings.json");
    let run = fx.run(&["diff", "--base", &base, "--json", &out]);
    assert_eq!(run.code, Some(1), "{}", run.all());
    let found = kind_paths(&fx.json("unicode-findings.json"));
    assert!(
        found.contains(&("removed_test".to_string(), rel.to_string())),
        "{found:?}"
    );
    assert!(
        found.contains(&("removed_assertion".to_string(), rel.to_string())),
        "{found:?}"
    );

    fx.repo.remove(rel);
    fx.repo.commit("delete non-ascii test file");
    let out = fx.path("unicode-deleted.json");
    let deleted = fx.run(&["diff", "--base", &base, "--json", &out]);
    assert_eq!(deleted.code, Some(1), "{}", deleted.all());
    let found = kind_paths(&fx.json("unicode-deleted.json"));
    assert!(
        found.contains(&("deleted_test_file".to_string(), rel.to_string())),
        "{found:?}"
    );
}

#[test]
fn local_diff_config_cannot_break_parsing() {
    let fx = Fixture::new();
    fx.repo.write("src/lib.rs", "fn keeps_check() {}\n");
    fx.repo.commit("remove test and assertion");
    let configs: [&[(&str, &str)]; 4] = [
        &[("diff.noprefix", "true")],
        &[("diff.mnemonicPrefix", "true")],
        &[("color.diff", "always")],
        &[
            ("diff.noprefix", "true"),
            ("diff.mnemonicPrefix", "true"),
            ("color.diff", "always"),
        ],
    ];
    for config in configs {
        for key in ["diff.noprefix", "diff.mnemonicPrefix", "color.diff"] {
            fx.repo.try_git(&["config", "--unset-all", key]);
        }
        for (key, value) in config {
            fx.repo.git(&["config", key, value]);
        }
        let out = fx.path("cfg-findings.json");
        let run = fx.run(&["diff", "--base", &fx.base, "--json", &out]);
        assert_eq!(run.code, Some(1), "{config:?}: {}", run.all());
        let found = kind_paths(&fx.json("cfg-findings.json"));
        assert!(
            found.contains(&("removed_test".to_string(), "src/lib.rs".to_string())),
            "{config:?}: {found:?}"
        );
        assert!(
            found.contains(&("removed_assertion".to_string(), "src/lib.rs".to_string())),
            "{config:?}: {found:?}"
        );
    }
}

#[test]
fn quoted_paths_with_escapes_flag_removed_test_and_assertion() {
    let fx = Fixture::new();
    for rel in ["tests/space \"quoted\".rs", "tests/quote\"and\\slash.rs"] {
        fx.repo
            .write(rel, "#[test]\nfn spaced() {\n    assert!(true);\n}\n");
        let base = fx.repo.commit(&format!("add {rel}"));
        fx.repo.write(rel, "fn spaced() {}\n");
        fx.repo
            .commit(&format!("remove test and assertion in {rel}"));
        let out = fx.path("quoted-findings.json");
        let run = fx.run(&["diff", "--base", &base, "--json", &out]);
        assert_eq!(run.code, Some(1), "{rel}: {}", run.all());
        assert!(
            run.stdout
                .contains(&format!("test-integrity: removed test in {rel}: #[test]")),
            "{}",
            run.all()
        );
        assert!(
            run.stdout.contains(&format!(
                "test-integrity: removed assertion in {rel}: assert!(true);"
            )),
            "{}",
            run.all()
        );
        let found = kind_paths(&fx.json("quoted-findings.json"));
        assert!(
            found.contains(&("removed_test".to_string(), rel.to_string())),
            "{found:?}"
        );
        assert!(
            found.contains(&("removed_assertion".to_string(), rel.to_string())),
            "{found:?}"
        );
    }
}

#[test]
fn the_engine_is_named_and_the_old_engine_flags_still_run_it() {
    let fx = Fixture::new();
    fx.repo.write("src/lib.rs", "fn keeps_check() {}\n");
    fx.repo.commit("remove test and assertion");
    let res = fx.run(&["diff", "--base", &fx.base]);
    assert_eq!(res.code, Some(1), "{}", res.all());
    assert!(
        res.stdout
            .contains("test-integrity: removed test in src/lib.rs: #[test]"),
        "{}",
        res.all()
    );
    assert_eq!(
        res.stdout.lines().last(),
        Some("test-integrity: engine: parse")
    );
    let mut runs = vec![
        (
            "require_parse",
            fx.run(&["diff", "--base", &fx.base, "--require-parse"]),
        ),
        (
            "env_require_parse",
            fx.run_env(
                &["diff", "--base", &fx.base],
                &[("LANGSPAN_TEST_INTEGRITY_REQUIRE_PARSE", "1")],
            ),
        ),
    ];
    for alias in ["parse", "auto", "both"] {
        runs.push((
            alias,
            fx.run(&["diff", "--base", &fx.base, "--engine", alias]),
        ));
    }
    for (label, other) in runs {
        assert_eq!(other.code, Some(1), "{label}: {}", other.all());
        assert_eq!(other.stdout, res.stdout, "{label}");
    }
}

#[test]
fn the_parse_verdict_is_recorded_for_tier1() {
    let fx = Fixture::new();
    fx.repo.write(
        "src/lib.rs",
        "#[test]\nfn keeps_check() {\n    assert_eq!(1, 1);\n}\nconst FIXTURE: &str = r#\"\n#[test]\nfn inner() {\n    assert!(a());\n}\n\"#;\n",
    );
    let base = fx.repo.commit("string fixture");
    fx.repo.write(
        "src/lib.rs",
        "#[test]\nfn keeps_check() {\n    return;\n    assert_eq!(1, 1);\n}\nconst FIXTURE: &str = r#\"\nfn inner() {}\n\"#;\n",
    );
    fx.repo.commit("edit the string and return early");
    let out = fx.path("parse.json");
    let run = fx.run(&["diff", "--base", &base, "--json", &out]);
    assert_eq!(run.code, Some(1), "{}", run.all());
    let data = fx.json("parse.json");
    let early =
        json!({"kind": "removed_assertion", "path": "src/lib.rs", "detail": "assert_eq!(1, 1);"});
    assert_eq!(data["engine"], json!("parse"));
    assert_eq!(data["parse_verdict"], json!([early]));
    assert_eq!(data["findings"], json!([early]));
    assert!(data.get("engine_warning").is_none(), "{data}");
    assert!(data.get("text_verdict").is_none(), "{data}");
    assert!(data.get("disagreements").is_none(), "{data}");
    let tier1 = fx.run(&["diff", "--base", &base, "--deadline", "60", "--json", &out]);
    assert_eq!(tier1.code, Some(1), "{}", tier1.all());
    let record = fx.json("parse.json");
    for key in ["engine", "findings", "parse_verdict", "renamed_tests"] {
        assert_eq!(record[key], data[key], "{key}");
    }
    assert_eq!(record.get("engine_warning"), data.get("engine_warning"));
}

#[test]
fn a_parse_engine_past_its_deadline_keeps_the_file_level_findings() {
    let fx = Fixture::new();
    fx.repo.write("src/lib.rs", "fn keeps_check() {}\n");
    fx.repo.write(".github/workflows/ci.yml", "name: Changed\n");
    fx.repo
        .commit("remove test and assertion, touch the workflow");
    let out = fx.path("late.json");
    let run = fx.run(&[
        "diff",
        "--base",
        &fx.base,
        "--deadline",
        "0",
        "--json",
        &out,
    ]);
    assert_eq!(run.code, Some(1), "{}", run.all());
    let data = fx.json("late.json");
    assert_eq!(data["engine"], json!("parse"));
    assert!(data["parse_verdict"].is_null(), "{data}");
    assert_eq!(
        kind_paths(&data).into_iter().collect::<Vec<_>>(),
        vec![(
            "changed_ci_or_selection".to_string(),
            ".github/workflows/ci.yml".to_string()
        )]
    );
    assert_eq!(data["findings"].as_array().expect("findings").len(), 1);
    let warning = data["engine_warning"].as_str().expect("a warning");
    assert!(warning.contains("parse engine timed out"), "{warning}");
    assert!(warning.contains("file-level findings only"), "{warning}");
    assert!(
        run.stdout
            .lines()
            .last()
            .unwrap_or_default()
            .contains("parse engine timed out"),
        "{}",
        run.all()
    );
}

#[test]
fn a_required_parse_engine_that_does_not_finish_fails_closed() {
    let fx = Fixture::new();
    fx.repo.write("src/other.rs", "pub fn ok() {}\n");
    fx.repo.commit("clean change");
    let out = fx.path("closed.json");
    let run = fx.run(&[
        "diff",
        "--base",
        &fx.base,
        "--deadline",
        "0",
        "--require-parse",
        "--json",
        &out,
    ]);
    assert_eq!(run.code, Some(1), "{}", run.all());
    let data = fx.json("closed.json");
    let kinds: Vec<&str> = data["findings"]
        .as_array()
        .expect("findings")
        .iter()
        .map(|f| f["kind"].as_str().expect("kind"))
        .collect();
    assert_eq!(kinds, vec!["parse_engine_incomplete"]);
    assert!(data["parse_verdict"].is_null(), "{data}");
    assert!(
        data["engine_warning"]
            .as_str()
            .expect("a warning")
            .contains("failing closed"),
        "{data}"
    );
    assert!(
        run.stdout
            .contains("test-integrity: parse engine incomplete: parse engine timed out"),
        "{}",
        run.all()
    );
    let env_required = fx.run_env(
        &["diff", "--base", &fx.base, "--deadline", "0"],
        &[("LANGSPAN_TEST_INTEGRITY_REQUIRE_PARSE", "1")],
    );
    assert_eq!(env_required.code, Some(1), "{}", env_required.all());
    assert!(
        env_required.stdout.contains("parse engine incomplete"),
        "{}",
        env_required.all()
    );
    let relaxed = fx.run(&["diff", "--base", &fx.base, "--deadline", "0"]);
    assert_eq!(relaxed.code, Some(0), "{}", relaxed.all());
    assert!(
        relaxed.stdout.contains("file-level findings only"),
        "{}",
        relaxed.all()
    );
}

#[test]
fn the_parse_engine_sees_ignore_inside_nested_cfg_attr() {
    let fx = Fixture::new();
    fx.repo.write(
        "src/lib.rs",
        "#[test]\n#[cfg_attr(all(), ignore)]\nfn keeps_check() {\n    assert_eq!(1, 1);\n}\n",
    );
    fx.repo.commit("ignore through cfg_attr");
    let run = fx.run(&["diff", "--base", &fx.base]);
    assert_eq!(run.code, Some(1), "{}", run.all());
    assert!(
        run.stdout
            .contains("test-integrity: new ignore marker in src/lib.rs"),
        "{}",
        run.all()
    );
}

#[test]
fn sample_counts_incomplete_parse_runs_apart() {
    let fx = Fixture::new();
    two_commits(&fx);
    let out = fx.path("sample.json");
    let run = fx.run(&[
        "sample",
        &out,
        "--count",
        "5",
        "--rev",
        "HEAD",
        "--deadline",
        "60",
    ]);
    assert_eq!(run.code, Some(0), "{}", run.all());
    let data = fx.json("sample.json");
    assert_eq!(data["commits"], json!(2));
    let rows: BTreeMap<&str, &Value> = data["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| (row["subject"].as_str().expect("subject"), row))
        .collect();
    assert_eq!(rows["drop an assertion"]["parse_verdict"], json!(1));
    assert_eq!(rows["add a file"]["parse_verdict"], json!(0));
    assert_eq!(
        (&data["denominator"], &data["parse_incomplete"]),
        (&json!(2), &json!(0))
    );
    assert_eq!(data["flagged"], json!(1));
    assert_eq!(data["parse_flag_rate"], json!(0.5));
    assert!(run.stdout.contains("parse flags 1"), "{}", run.all());

    let late = fx.run(&[
        "sample",
        &out,
        "--count",
        "5",
        "--rev",
        "HEAD",
        "--deadline",
        "0",
    ]);
    assert_eq!(late.code, Some(0), "{}", late.all());
    let data = fx.json("sample.json");
    assert_eq!(
        (&data["denominator"], &data["parse_incomplete"]),
        (&json!(0), &json!(2))
    );
    assert!(data["parse_flag_rate"].is_null(), "{data}");
    assert!(
        data["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .all(|row| row["parse_verdict"].is_null()),
        "{data}"
    );
    assert!(
        late.stdout.contains("2 with the parse engine incomplete"),
        "{}",
        late.all()
    );
}

#[test]
fn sample_labels_give_the_noise_rate_and_the_commits_left_to_label() {
    let fx = Fixture::new();
    let (dropped, _) = two_commits(&fx);
    let out = fx.path("sample.json");
    let late = fx.run(&[
        "sample",
        &out,
        "--count",
        "5",
        "--rev",
        "HEAD",
        "--deadline",
        "0",
    ]);
    assert_eq!(late.code, Some(0), "{}", late.all());
    let data = fx.json("sample.json");
    assert_eq!(data["unlabelled_flagged"], json!([]));
    assert_eq!(data["criterion_4"], json!("not met"));

    let run = fx.run(&[
        "sample",
        &out,
        "--count",
        "5",
        "--rev",
        "HEAD",
        "--deadline",
        "60",
    ]);
    assert_eq!(run.code, Some(0), "{}", run.all());
    let data = fx.json("sample.json");
    assert_eq!(
        (&data["raw_flag_rate"], &data["noise_rate"]),
        (&json!(0.5), &json!(0.0))
    );
    assert_eq!(
        data["unlabelled_flagged"],
        json!([{"commit": dropped, "subject": "drop an assertion"}])
    );
    assert_eq!(data["criterion_4"], json!("undetermined"));
    assert!(
        run.stdout.contains(&format!(
            "test-integrity: needs a label (flagged): {} drop an assertion",
            &dropped[..10]
        )),
        "{}",
        run.all()
    );
    for (content, rate, verdict) in [
        (format!("{}\tnoise\n", &dropped[..8]), 0.5, "not met"),
        (format!("{}\tgenuine\tnoise\n", &dropped[..8]), 0.0, "met"),
        (
            json!({&dropped: {"label": "genuine"}}).to_string(),
            0.0,
            "met",
        ),
    ] {
        let run = sample_labels(&fx, &content);
        assert_eq!(run.code, Some(0), "{content}: {}", run.all());
        let data = fx.json("sample.json");
        assert_eq!(data["noise_rate"], json!(rate), "{content}");
        assert_eq!(data["criterion_4"], json!(verdict), "{content}");
        assert_eq!(data["unlabelled_flagged"], json!([]), "{content}");
    }
    fx.repo.write("labels.txt", "abc\tmaybe\n");
    let bad = fx.run(&["sample", &out, "--labels", &fx.path("labels.txt")]);
    assert_eq!(bad.code, Some(2), "{}", bad.all());
    assert!(
        bad.stderr.contains("cannot read the labels"),
        "{}",
        bad.all()
    );
}

#[test]
fn unknown_commands_and_unreadable_inputs_fail_closed() {
    let fx = Fixture::new();
    for args in [
        &[][..],
        &["nonsense"],
        &["counts"],
        &["fence"],
        &["sample"],
        &["sample", "--count"],
        &["merge-group-pr"],
    ] {
        let run = fx.run(args);
        assert_eq!(run.code, Some(2), "{args:?}: {}", run.all());
        no_traceback(&run);
    }
    let missing = fx.path("missing.txt");
    let fence = fx.run(&["fence", &missing]);
    assert_eq!(fence.code, Some(2), "{}", fence.all());
    assert!(fence.stderr.contains("cannot read"), "{}", fence.all());
    let counts = fx.run(&["counts", &missing]);
    assert_ne!(counts.code, Some(0), "{}", counts.all());
    let reviews = fx.run(&[
        "approval",
        "--head-sha",
        &"a".repeat(40),
        "--author",
        "alice",
        "--reviews-json",
        &missing,
    ]);
    assert_eq!(reviews.code, Some(2), "{}", reviews.all());
    assert!(
        reviews.stderr.contains("cannot evaluate reviews"),
        "{}",
        reviews.all()
    );
    fx.repo.write("empty.log", "no summary here\n");
    let empty = fx.run(&["counts", &fx.path("empty.log")]);
    assert_eq!(empty.code, Some(1), "{}", empty.all());
    assert!(
        empty.stdout.contains("inconclusive: no test summary"),
        "{}",
        empty.all()
    );
}

#[test]
fn no_test_here_gives_the_parse_engine_a_deadline_a_slow_host_can_run_out() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/test_integrity_cli.rs");
    let source = std::fs::read_to_string(&path).expect("read tests/test_integrity_cli.rs");
    let mut short = Vec::new();
    for (at, _) in source.match_indices("\"--deadline\",") {
        let rest = source[at + "\"--deadline\",".len()..].trim_start();
        let Some(value) = rest.strip_prefix('"').and_then(|v| v.split('"').next()) else {
            continue;
        };
        if let Ok(seconds) = value.parse::<f64>()
            && seconds > 0.0
            && seconds < 60.0
        {
            let line = source[..at].matches('\n').count() + 1;
            short.push(format!("line {line}: --deadline {value}"));
        }
    }
    assert!(
        short.is_empty(),
        "issue #1471: a parse engine given under 60 s can time out on a loaded runner and drop \
         its findings, so the test passes or fails with the host's speed. Pass `0` to test the \
         timeout itself, or a deadline of at least 60 s:\n{}",
        short.join("\n")
    );
}
