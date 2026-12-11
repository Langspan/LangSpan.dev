use crate::py;
use std::path::{Path, PathBuf};

const FN_PREFIXES: [&str; 4] = ["fn ", "pub fn ", "pub(crate) fn ", "pub(super) fn "];

fn read_utf8(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| py::os_error(&e, path))?;
    String::from_utf8(bytes).map_err(|e| py::decode_error(e.as_bytes(), &e.utf8_error()))
}

fn clean(path: &str) -> PathBuf {
    Path::new(path).components().collect()
}

pub fn rust_transitions(readme: &Path) -> Result<Vec<(PathBuf, String)>, String> {
    let markdown = read_utf8(readme)?;
    let references: Vec<(PathBuf, String)> = markdown
        .split('`')
        .skip(1)
        .step_by(2)
        .filter_map(|span| span.split_once(".rs::"))
        .map(|(module, function)| (clean(&format!("{module}.rs")), function.to_string()))
        .collect();
    if references.is_empty() {
        let parent = readme.parent().unwrap_or(Path::new("."));
        return Err(format!(
            "{} must name its Rust transitions",
            parent.display()
        ));
    }
    Ok(references)
}

fn check_model(model: &Path) -> Result<(), String> {
    for (path, function) in rust_transitions(&model.join("README.md"))? {
        let source = read_utf8(&path)?;
        let signatures: Vec<String> = FN_PREFIXES
            .iter()
            .map(|prefix| format!("{prefix}{function}("))
            .collect();
        let declared = source.split('\n').any(|line| {
            let line = line.trim_start_matches(char::is_whitespace);
            signatures.iter().any(|s| line.starts_with(s.as_str()))
        });
        if !declared {
            return Err(format!(
                "review {}: {} no longer declares {function}",
                model.display(),
                path.display()
            ));
        }
    }
    Ok(())
}

fn run() -> Result<(), String> {
    let root = Path::new("docs/evidence/models");
    let mut models = Vec::new();
    for entry in std::fs::read_dir(root).map_err(|e| py::os_error(&e, root))? {
        let path = root.join(entry.map_err(|e| py::os_error(&e, root))?.file_name());
        if path.is_dir() {
            models.push(path);
        }
    }
    models.sort();
    if models.is_empty() {
        return Err("no model directories in docs/evidence/models".to_string());
    }
    models.iter().try_for_each(|model| check_model(model))
}

pub fn main(_args: &[String]) -> i32 {
    match run() {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("model-refs: {e}");
            1
        }
    }
}
