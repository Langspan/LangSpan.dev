use crate::py::{self, read_text};
use crate::re;
use std::collections::{BTreeMap, HashSet};
use std::process::Command;

pub type Outcome = Result<(Vec<String>, Vec<String>), String>;

pub fn git(root: &str, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["-c", "core.quotePath=false"])
        .args(["-c", "diff.autoRefreshIndex=false"])
        .args(args)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| py::universal_newlines(String::from_utf8_lossy(&out.stdout).into_owned()))
}

pub fn land_target(root: &str) -> (String, String) {
    let config =
        read_text(&std::path::Path::new(root).join(".langspan/land.json")).unwrap_or_default();
    let field = |name: &str, default: &str| {
        config
            .split_once(&format!("\"{name}\""))
            .and_then(|(_, after)| after.trim_start().strip_prefix(':'))
            .and_then(|after| after.trim_start().strip_prefix('"'))
            .and_then(|after| after.split_once('"'))
            .map(|(value, _)| value)
            .filter(|value| !value.is_empty() && !value.contains('\\'))
            .unwrap_or(default)
            .to_string()
    };
    (field("remote", "origin"), field("onto", "main"))
}

pub fn land_refs(root: &str) -> [String; 2] {
    let (remote, onto) = land_target(root);
    [
        format!("refs/langspan/land/{remote}/{onto}"),
        format!("refs/remotes/{remote}/{onto}"),
    ]
}

fn added_lines(root: &str, base: &str, added: &mut BTreeMap<String, HashSet<usize>>) {
    let diff = git(
        root,
        &[
            "diff",
            "-U0",
            "--no-color",
            "--no-ext-diff",
            "--no-renames",
            base,
            "--",
        ],
    )
    .unwrap_or_default();
    let mut path: Option<String> = None;
    for line in diff.split('\n') {
        if line.starts_with("+++ ") {
            path = line.strip_prefix("+++ b/").map(str::to_string);
        } else if line.starts_with("@@")
            && let Some(p) = &path
            && let Some(m) = re!(r"^@@ -\S+ \+(\d+)(?:,(\d+))? @@").captures(line)
        {
            let first: usize = m[1].parse().unwrap_or(0);
            let count: usize = m.get(2).map_or(1, |c| c.as_str().parse().unwrap_or(0));
            added
                .entry(p.clone())
                .or_default()
                .extend(first..first + count);
        }
    }
}

fn resolve_base(root: &str, target: &str) -> Option<String> {
    git(root, &["merge-base", "HEAD", target])
        .or_else(|| {
            git(
                root,
                &[
                    "rev-parse",
                    "--verify",
                    "-q",
                    &format!("{target}^{{commit}}"),
                ],
            )
        })
        .map(|b| py::strip(&b).to_string())
        .filter(|b| !b.is_empty())
}

fn comparison_base(root: &str) -> Option<String> {
    if let Some(explicit) = std::env::var("LANGSPAN_GATE_BASE")
        .ok()
        .filter(|base| !base.is_empty())
    {
        return resolve_base(root, &explicit);
    }
    let mut targets = Vec::new();
    if let Some(upstream) = git(root, &["rev-parse", "--verify", "-q", "@{upstream}"])
        .map(|u| py::strip(&u).to_string())
        .filter(|u| !u.is_empty())
    {
        targets.push(upstream);
    }
    targets.extend(land_refs(root));
    targets
        .into_iter()
        .find_map(|target| resolve_base(root, &target))
}

pub struct Added {
    lines: BTreeMap<String, HashSet<usize>>,
    untracked: HashSet<String>,
    pub has_base: bool,
}

impl Added {
    pub fn since_base(root: &str) -> Added {
        let mut lines = BTreeMap::new();
        added_lines(root, "HEAD", &mut lines);
        let base = comparison_base(root);
        if let Some(base) = &base {
            added_lines(root, base, &mut lines);
        }
        let others = git(root, &["ls-files", "--others", "--exclude-standard", "-z"]);
        Added {
            lines,
            untracked: others
                .unwrap_or_default()
                .split('\0')
                .map(str::to_string)
                .collect(),
            has_base: base.is_some(),
        }
    }

    pub fn has(&self, (path, line): &(String, usize)) -> bool {
        self.untracked.contains(path) || self.lines.get(path).is_some_and(|new| new.contains(line))
    }
}
