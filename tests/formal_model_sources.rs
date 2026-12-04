use std::fs;
use std::path::Path;

fn check_rust_transitions(model: &str) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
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
