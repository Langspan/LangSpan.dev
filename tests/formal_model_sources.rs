use std::fs;
use std::path::Path;
use std::process::Command;

mod support;

fn check_rust_transitions(model: &str) {
    check_rust_transitions_in(Path::new(env!("CARGO_MANIFEST_DIR")), model);
}

fn check_rust_transitions_in(root: &Path, model: &str) {
    let readme = root.join(format!("docs/evidence/models/{model}/README.md"));
    let markdown = fs::read_to_string(&readme)
        .unwrap_or_else(|err| panic!("read {}: {err}", readme.display()));
    let references: Vec<_> = markdown
        .split('`')
        .skip(1)
        .step_by(2)
        .filter_map(|span| span.split_once(".rs::"))
        .collect();
    assert!(
        !references.is_empty(),
        "{model} must name its Rust transitions"
    );
    for (module, function) in references {
        let path = root.join(format!("{module}.rs"));
        let source = fs::read_to_string(&path)
            .unwrap_or_else(|err| panic!("review {model}: cannot read {}: {err}", path.display()));
        let signature = format!("{function}(");
        assert!(
            source.lines().any(|line| {
                let declaration = line.trim_start();
                ["pub(crate) fn ", "pub(super) fn ", "pub fn ", "fn "]
                    .iter()
                    .any(|prefix| {
                        declaration
                            .strip_prefix(prefix)
                            .is_some_and(|rest| rest.starts_with(&signature))
                    })
            }),
            "review {model}: {module}.rs no longer declares {function}"
        );
    }
}

#[test]
fn lease_ownership_names_its_rust_transitions() {
    check_rust_transitions("lease-ownership");
}

#[test]
fn conflicting_edits_names_its_rust_transitions() {
    check_rust_transitions("conflicting-edits");
}

#[test]
fn stale_agent_recovery_names_its_rust_transitions() {
    check_rust_transitions("stale-agent-recovery");
}

#[test]
fn concurrent_landing_and_promotion_names_its_rust_transitions() {
    check_rust_transitions("concurrent-landing-and-promotion");
}

#[test]
fn tier1_and_rust_agree_on_model_references() {
    let root = support::scratch_dir("ls-model-refs");
    let model = root.join("docs/evidence/models/fixture");
    fs::create_dir_all(&model).unwrap();
    fs::write(root.join("transitions.rs"), "  pub(super) fn grant() {}\n").unwrap();
    let good = "Ignore transitions.rs::outside. Check `transitions.rs::grant`.";
    for (markdown, expected) in [
        (good.to_owned(), true),
        (format!("{good} Check `transitions.rs::release`."), false),
    ] {
        fs::write(model.join("README.md"), markdown).unwrap();
        let rust = std::panic::catch_unwind(|| check_rust_transitions_in(&root, "fixture"));
        assert_eq!(rust.is_ok(), expected);
        let script = Command::new("python3")
            .args([
                "-I",
                "-B",
                concat!(env!("CARGO_MANIFEST_DIR"), "/scripts/model-refs.py"),
            ])
            .current_dir(&root)
            .output()
            .unwrap();
        let report = String::from_utf8_lossy(&script.stderr);
        assert_eq!(script.status.success(), expected, "{report}");
        if !expected {
            assert!(
                report.contains("transitions.rs no longer declares release"),
                "{report}"
            );
        }
    }
    fs::remove_dir_all(root).unwrap();
}
