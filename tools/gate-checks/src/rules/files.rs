use super::common::git;
use crate::py;

const EXEMPT_PYTHON: &str = "fuzz/corpus/graph_python/sample.py";
const PROSE: [(&str, usize, usize); 2] = [("AGENTS.md", 1447, 19), ("CLAUDE.md", 241, 4)];

fn python_files(root: &str) -> Result<Vec<String>, String> {
    let args = [
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
        "--",
        "*.py",
    ];
    let Some(out) = git(root, &args) else {
        return Err(format!(
            "counting Python files needs `git ls-files`, and {root} isn't a Git work tree"
        ));
    };
    let mut files: Vec<String> = out
        .split('\0')
        .filter(|path| !path.is_empty() && py::join(root, path).is_file())
        .map(str::to_string)
        .collect();
    files.sort();
    files.dedup();
    Ok(files)
}

pub fn check(root: &str) -> Result<Vec<String>, String> {
    let mut refused = Vec::new();
    for path in python_files(root)?
        .iter()
        .filter(|path| *path != EXEMPT_PYTHON)
    {
        refused.push(format!(
            "{path}: a Python file; write new tooling in Rust (tools/gate-checks or a langspan subcommand)"
        ));
    }
    for (file, bytes, lines) in PROSE {
        let text = std::fs::read(py::join(root, file)).unwrap_or_default();
        let long = text.iter().filter(|&&b| b == b'\n').count();
        if text.len() > bytes || long > lines {
            refused.push(format!(
                "{file}: {} bytes in {long} lines, at most {bytes} in {lines}; it is loaded into every agent session, so keep it to pointers: put the detail in the doc that owns it (docs/engineering/catalog.md routes topics) and link it",
                text.len()
            ));
        }
    }
    Ok(refused)
}
