//! The engineering knowledge (docs/engineering/maintaining.md): the catalog,
//! the principles, the skills and the evaluation cases stay consistent, no
//! principle disappears, and the tools the skills rely on catch what they
//! promise to catch. Needs `python3` 3.9 or later on `PATH`.

mod support;

use std::fs;
use std::process::Command;

fn repo() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn python(args: &[&str]) -> (bool, String) {
    let output = Command::new("python3")
        .args(["-I", "-B"])
        .args(args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("the knowledge check needs python3 on PATH");
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.success(), report)
}

fn gate_checks(args: &[&str]) -> (bool, String) {
    let output = support::gate_checks_command(args[0])
        .args(&args[1..])
        .output()
        .expect("run gate-checks");
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.success(), report)
}

#[test]
fn the_skill_runner_reports_incomplete_host_sessions() {
    let (ok, report) = python(&["benchmarks/skills/test_run.py"]);
    assert!(ok, "{report}");
}

#[test]
fn independent_engineering_oracles_reject_the_known_defects() {
    let (ok, report) = python(&["benchmarks/skills/outcomes/test_fixtures.py"]);
    assert!(ok, "{report}");
}

#[test]
fn the_catalog_skills_principles_and_coverage_agree() {
    let (ok, report) = gate_checks(&["knowledge-check", "--check", "."]);
    assert!(ok, "{report}");
}

/// A scratch copy of everything the knowledge check reads.
fn knowledge_copy(name: &str) -> std::path::PathBuf {
    let root = support::scratch_dir(&format!("ls-k-{name}"));
    let copy = |rel: &str| {
        let to = root.join(rel);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::copy(repo().join(rel), &to).unwrap();
    };
    for rel in [
        "docs/engineering/catalog.md",
        "docs/engineering/sources.md",
        "docs/engineering/coverage.md",
        "docs/engineering/examples.md",
        "docs/engineering-standard.md",
        "docs/engineering.md",
        "benchmarks/skills/cases.json",
    ] {
        copy(rel);
    }
    let skills = root.join(".agents/skills");
    let links = root.join(".claude/skills");
    fs::create_dir_all(&links).unwrap();
    for entry in fs::read_dir(repo().join(".agents/skills")).unwrap() {
        let name = entry.unwrap().file_name();
        let name = name.to_str().unwrap();
        copy(&format!(".agents/skills/{name}/SKILL.md"));
        #[cfg(unix)]
        std::os::unix::fs::symlink(format!("../../.agents/skills/{name}"), links.join(name))
            .unwrap();
    }
    let standard = fs::read_to_string(root.join("docs/engineering-standard.md")).unwrap();
    for token in standard.split('`').skip(1).step_by(2) {
        if token.is_empty()
            || token.contains(' ')
            || token.starts_with('/')
            || token.contains("..")
            || !repo().join(token).is_file()
        {
            continue;
        }
        let stub = root.join(token);
        if !stub.exists() {
            fs::create_dir_all(stub.parent().unwrap()).unwrap();
            fs::write(&stub, "").unwrap();
        }
    }
    assert!(skills.is_dir());
    root
}

#[test]
fn the_knowledge_check_fails_when_a_principle_disappears() {
    if !repo().join("docs/engineering/catalog.md").is_file() {
        eprintln!("skipped: no docs/engineering/catalog.md, so no engineering knowledge to mutate");
        return;
    }
    let root = knowledge_copy("knowledge");
    let catalog = root.join("docs/engineering/catalog.md");
    let text = fs::read_to_string(&catalog).unwrap();
    let without: String = text
        .lines()
        .filter(|line| !line.starts_with("| VER-007 |"))
        .map(|line| format!("{line}\n"))
        .collect();
    fs::write(&catalog, without).unwrap();
    let (ok, report) = gate_checks(&["knowledge-check", "--check", root.to_str().unwrap()]);
    let _ = fs::remove_dir_all(&root);
    assert!(!ok, "a removed principle passed the check");
    assert!(report.contains("principle VER-007 disappeared"), "{report}");
}

#[test]
fn the_knowledge_check_names_each_catalog_skill_that_is_missing() {
    if !repo().join("docs/engineering/catalog.md").is_file() {
        eprintln!("skipped: no docs/engineering/catalog.md, so no engineering knowledge to check");
        return;
    }
    let root = knowledge_copy("no-skills");
    fs::remove_dir_all(root.join(".agents/skills")).unwrap();
    fs::remove_dir_all(root.join(".claude/skills")).unwrap();
    let (ok, report) = gate_checks(&["knowledge-check", "--check", root.to_str().unwrap()]);
    let _ = fs::remove_dir_all(&root);
    assert!(!ok, "a catalog without its skills passed the check");
    assert!(!report.contains("Traceback"), "{report}");
    assert!(
        report.contains(
            "catalog names skill test-integrity but .agents/skills/test-integrity/SKILL.md is missing; add the skill or remove it from the catalog"
        ),
        "{report}"
    );
}

// A plain YAML scalar ends at ": " (a mapping) or " #" (a comment), so a
// host with a real YAML parser reads a different description or none, as
// e2e-inc/e2e's skill test guards (packages/e2e/tests/unit/skill.test.ts).
#[test]
fn the_knowledge_check_fails_a_description_yaml_would_misread() {
    if !repo().join("docs/engineering/catalog.md").is_file() {
        eprintln!("skipped: no docs/engineering/catalog.md, so no engineering knowledge to mutate");
        return;
    }
    for (case, text) in [
        ("colon", "Use when asked: review a diff."),
        ("comment", "Use when asked to review #1 first."),
    ] {
        let root = knowledge_copy(&format!("y-{case}"));
        let skill = root.join(".agents/skills/test-integrity/SKILL.md");
        let original = fs::read_to_string(&skill).unwrap();
        let line = original
            .lines()
            .find(|line| line.starts_with("description: "))
            .unwrap();
        fs::write(
            &skill,
            original.replace(line, &format!("description: {text}")),
        )
        .unwrap();
        let (ok, report) = gate_checks(&["knowledge-check", "--check", root.to_str().unwrap()]);
        let _ = fs::remove_dir_all(&root);
        assert!(!ok, "{case}: a description YAML misreads passed the check");
        assert!(
            report.contains("test-integrity/SKILL.md: description must be a plain YAML scalar"),
            "{case}: {report}"
        );
    }
}

#[test]
fn a_test_run_that_ran_nothing_is_not_green() {
    let dir = support::scratch_dir("ls-integrity");
    fs::create_dir_all(&dir).unwrap();
    let cases = [
        (
            "Summary [   1.2s] 0 tests run: 0 passed, 3 skipped\n",
            false,
        ),
        (
            "Summary [   1.2s] 12 tests run: 11 passed, 1 failed, 0 skipped\n",
            false,
        ),
        (
            "Summary [65s] 218 tests run: 218 passed (1 slow), 0 skipped\n",
            true,
        ),
        (
            "Summary [65s] 218 tests run: 217 passed (1 slow), 1 failed, 0 skipped\n",
            false,
        ),
        ("no summary at all\n", false),
        (
            "test result: ok. 1 passed; 0 failed; 0 ignored\nSummary [1s] 0 tests run: 0 passed, 2 skipped\n",
            false,
        ),
        (
            "test result: FAILED. 1 passed; 0 failed; 0 ignored\n",
            false,
        ),
        (
            "Summary [   1.2s] 12 tests run: 12 passed, 0 skipped\n",
            true,
        ),
        (
            "test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured\n",
            true,
        ),
    ];
    for (n, (output, green)) in cases.iter().enumerate() {
        let file = dir.join(format!("run-{n}.txt"));
        fs::write(&file, output).unwrap();
        let (ok, report) = python(&[
            "scripts/test-integrity.py",
            "counts",
            file.to_str().unwrap(),
        ]);
        assert_eq!(ok, *green, "{output:?}: {report}");
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn test_integrity_diff_reports_findings_and_json() {
    let (ok, report) = python(&["tests/test_integrity.py"]);
    assert!(ok, "{report}");
}

#[test]
fn the_experiment_ledger_keeps_rejected_trials() {
    let dir = support::scratch_dir("ls-ledger");
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("ledger.jsonl");
    let file = file.to_str().unwrap();
    for verdict in ["kept", "rejected"] {
        let (ok, report) = gate_checks(&[
            "experiment-ledger",
            "add",
            "--file",
            file,
            "--hypothesis",
            "one connection",
            "--revision",
            "abc",
            "--command",
            "bench",
            "--metric",
            "p99_ms=1.0",
            "--verdict",
            verdict,
        ]);
        assert!(ok, "{report}");
    }
    let (ok, report) = gate_checks(&["experiment-ledger", "show", "--file", file]);
    let _ = fs::remove_dir_all(&dir);
    assert!(ok, "{report}");
    assert!(report.contains("2 trials, 1 kept, 1 rejected"), "{report}");
}

#[test]
fn the_experiment_ledger_refuses_an_unknown_verdict_and_a_corrupt_ledger() {
    let dir = support::scratch_dir("ls-ledger-refuses");
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("ledger.jsonl");
    let (ok, report) = gate_checks(&[
        "experiment-ledger",
        "add",
        "--file",
        file.to_str().unwrap(),
        "--hypothesis",
        "one connection",
        "--revision",
        "abc",
        "--command",
        "bench",
        "--verdict",
        "maybe",
    ]);
    assert!(!ok, "{report}");
    assert!(report.contains("invalid choice: 'maybe'"), "{report}");
    assert!(!file.exists());
    fs::write(&file, "{not json\n").unwrap();
    let (ok, report) = gate_checks(&[
        "experiment-ledger",
        "show",
        "--file",
        file.to_str().unwrap(),
    ]);
    let _ = fs::remove_dir_all(&dir);
    assert!(!ok, "{report}");
    assert!(report.contains("not a JSON row"), "{report}");
}

#[test]
fn the_knowledge_check_skips_only_when_the_catalog_and_skills_are_both_absent() {
    let root = support::scratch_dir("ls-k-absent");
    fs::create_dir_all(&root).unwrap();
    let check =
        |dir: &std::path::Path| gate_checks(&["knowledge-check", "--check", dir.to_str().unwrap()]);
    let (ok, report) = check(&root);
    assert!(ok, "{report}");
    assert!(
        report.contains("no engineering knowledge to check"),
        "{report}"
    );
    fs::create_dir_all(root.join(".agents/skills/x")).unwrap();
    let (ok, report) = check(&root);
    assert!(!ok, "skills without a catalog passed the check");
    assert!(
        report.contains(
            ".agents/skills exists but docs/engineering/catalog.md is missing; restore the catalog or remove the skills"
        ),
        "{report}"
    );
    let typo = root.join("no-such-root");
    let (ok, report) = check(&typo);
    assert!(!ok, "a root that does not exist passed the check");
    assert!(
        report.contains("is not a directory; pass the repository root"),
        "{report}"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_knowledge_check_requires_each_superseded_principle_to_name_an_active_replacement() {
    if !repo().join("docs/engineering/catalog.md").is_file() {
        eprintln!("skipped: no docs/engineering/catalog.md, so no engineering knowledge to mutate");
        return;
    }
    let replace_ver007 = |root: &std::path::Path, defined: &str| {
        let catalog = root.join("docs/engineering/catalog.md");
        let text = fs::read_to_string(&catalog).unwrap();
        let mut replaced = false;
        let updated: String = text
            .lines()
            .map(|line| {
                if line.starts_with("| VER-007 |") {
                    replaced = true;
                    format!("| VER-007 | Test integrity | {defined} | SRC-001 |\n")
                } else {
                    format!("{line}\n")
                }
            })
            .collect();
        assert!(replaced, "VER-007 row not found in catalog");
        fs::write(&catalog, updated).unwrap();
    };
    for (case, defined, expected) in [
        (
            "bare",
            "Superseded",
            "VER-007 is superseded and must name its replacement ID as 'Superseded by ID'",
        ),
        (
            "missing",
            "Superseded by VER-999",
            "VER-007 is superseded by VER-999, whose replacement chain does not end at an active principle (stopped at VER-999)",
        ),
        (
            "cycle",
            "Superseded by VER-007",
            "VER-007 is superseded by VER-007, whose replacement chain does not end at an active principle (stopped at VER-007)",
        ),
    ] {
        let root = knowledge_copy(&format!("sup-{case}"));
        replace_ver007(&root, defined);
        let (ok, report) = gate_checks(&["knowledge-check", "--check", root.to_str().unwrap()]);
        let _ = fs::remove_dir_all(&root);
        assert!(!ok, "{case}: invalid superseded row passed the check");
        assert!(report.contains(expected), "{case}: {report}");
    }
    let root = knowledge_copy("sup-valid");
    replace_ver007(&root, "Superseded by VER-001");
    let (_, report) = gate_checks(&["knowledge-check", "--check", root.to_str().unwrap()]);
    let _ = fs::remove_dir_all(&root);
    assert!(
        !report.contains("VER-007") && !report.contains("superseded"),
        "valid superseded row triggered a superseded error: {report}"
    );
}

#[test]
fn the_knowledge_check_requires_each_principle_criterion_to_name_a_check_or_convention() {
    if !repo().join("docs/engineering/catalog.md").is_file() {
        eprintln!("skipped: no docs/engineering/catalog.md, so no engineering knowledge to mutate");
        return;
    }
    let original_row = "| Hitstop | Give a consequential action a brief, distinct response without blocking input. | Convention: a reviewer judges whether the feedback is noticeable. |";
    let expected = "docs/engineering-standard.md: Hitstop: its criterion names no existing check and isn't marked Convention:; name the file that enforces it or start with \"Convention: <why a person must judge it>\"";
    let clean = knowledge_copy("crit-clean");
    let (_, report) = gate_checks(&["knowledge-check", "--check", clean.to_str().unwrap()]);
    let _ = fs::remove_dir_all(&clean);
    assert!(
        !report.contains("its criterion names no existing check"),
        "clean copy triggered a criterion error: {report}"
    );
    for (case, criterion) in [
        ("neither", "Check that feedback is noticeable."),
        ("missing-path", "`tests/no_such_check.rs`."),
        ("bare-convention", "Convention:"),
    ] {
        let root = knowledge_copy(&format!("crit-{case}"));
        let standard = root.join("docs/engineering-standard.md");
        let text = fs::read_to_string(&standard).unwrap();
        assert!(text.contains(original_row), "Hitstop row not found");
        let replacement = format!(
            "| Hitstop | Give a consequential action a brief, distinct response without blocking input. | {criterion} |"
        );
        fs::write(&standard, text.replace(original_row, &replacement)).unwrap();
        let (ok, report) = gate_checks(&["knowledge-check", "--check", root.to_str().unwrap()]);
        let _ = fs::remove_dir_all(&root);
        assert!(!ok, "{case}: invalid criterion passed the check");
        assert!(report.contains(expected), "{case}: {report}");
    }
    let root = knowledge_copy("crit-script");
    let standard = root.join("docs/engineering-standard.md");
    let text = fs::read_to_string(&standard).unwrap();
    let replacement = "| Hitstop | Give a consequential action a brief, distinct response without blocking input. | `tools/gate-checks/src/cmd/fixed_sleeps.rs`. |";
    fs::write(&standard, text.replace(original_row, replacement)).unwrap();
    let (_, report) = gate_checks(&["knowledge-check", "--check", root.to_str().unwrap()]);
    let _ = fs::remove_dir_all(&root);
    assert!(
        !report.contains("Hitstop") && !report.contains("its criterion names no existing check"),
        "criterion naming an existing script failed the check: {report}"
    );
}
