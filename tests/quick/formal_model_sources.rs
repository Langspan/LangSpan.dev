use crate::support;
use std::fs;
use std::path::Path;

fn check_rust_transitions(root: &Path, model: &str) {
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
fn every_model_names_rust_transitions_that_exist() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let models = fs::read_dir(root.join("docs/evidence/models")).unwrap();
    let models: Vec<_> = models
        .map(|entry| entry.unwrap())
        .filter(|entry| entry.file_type().unwrap().is_dir())
        .map(|entry| entry.file_name().into_string().unwrap())
        .collect();
    assert!(models.len() >= 3, "{models:?}");
    for model in models {
        check_rust_transitions(root, &model);
    }
}

#[test]
fn a_model_that_names_a_missing_function_is_refused() {
    let root = support::scratch_dir("ls-model-refs");
    let model = root.join("docs/evidence/models/fixture");
    fs::create_dir_all(&model).unwrap();
    fs::write(root.join("transitions.rs"), "  pub(super) fn grant() {}\n").unwrap();
    for (function, expected) in [("grant", true), ("release", false)] {
        let text = format!("Not transitions.rs::outside, but `transitions.rs::{function}`.");
        fs::write(model.join("README.md"), text).unwrap();
        let checked = std::panic::catch_unwind(|| check_rust_transitions(&root, "fixture"));
        assert_eq!(checked.is_ok(), expected, "{function}");
    }
    fs::remove_dir_all(root).unwrap();
}
