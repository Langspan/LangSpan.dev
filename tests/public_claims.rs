use std::path::Path;
use std::process::Command;

const INTERNAL: &[&str] = &["docs/mission.md", "docs/evidence/"];

const REFUSED: &[(&str, &str)] = &[
    (
        "| as a |",
        "the internal planning form (docs/mission.md); write ordinary prose with an example",
    ),
    (
        "| i want |",
        "the internal planning form (docs/mission.md); write ordinary prose with an example",
    ),
    ("jira integration", "a Jira integration, which is not built"),
    (
        "integrates with jira",
        "a Jira integration, which is not built",
    ),
    ("jira support", "a Jira integration, which is not built"),
    (
        "github issues integration",
        "a GitHub issues integration, which is not built",
    ),
    (
        "integrates with github issues",
        "a GitHub issues integration, which is not built",
    ),
    (
        "github issues support",
        "a GitHub issues integration, which is not built",
    ),
];

fn public_markdown(root: &Path) -> Vec<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-files", "-z", "--", "*.md"])
        .output()
        .unwrap();
    assert!(output.status.success(), "git ls-files failed");
    String::from_utf8(output.stdout)
        .unwrap()
        .split('\0')
        .filter(|path| !path.is_empty() && !INTERNAL.iter().any(|skip| path.starts_with(skip)))
        .map(str::to_owned)
        .collect()
}

fn refusals(file: &str, text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let lower = line.to_lowercase();
        for (phrase, why) in REFUSED {
            if lower.contains(phrase) {
                found.push(format!("{file}:{}: \"{phrase}\" states {why}", index + 1));
            }
        }
    }
    found
}

#[test]
fn a_planted_planning_form_or_jira_claim_is_refused() {
    let planted = "Intro\n| As a | developer |\nLangSpan integrates with Jira.\n";
    assert_eq!(refusals("x.md", planted).len(), 2);
    assert!(refusals("x.md", "Jira epics describe the intended workflow.\n").is_empty());
    assert_eq!(
        refusals("x.md", "LangSpan integrates with GitHub issues.\n").len(),
        1
    );
}

#[test]
fn public_markdown_keeps_the_planning_form_and_unbuilt_integrations_out() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let files = public_markdown(root);
    assert!(
        files.len() > 50,
        "public_markdown found only {} files; the scan is broken",
        files.len()
    );
    let found: Vec<String> = files
        .iter()
        .flat_map(|file| {
            refusals(
                file,
                &std::fs::read_to_string(root.join(file))
                    .unwrap_or_else(|e| panic!("cannot read {file}: {e}")),
            )
        })
        .collect();
    assert!(
        found.is_empty(),
        "public docs keep out the internal planning form and integrations that aren't built; \
         reword each line as ordinary prose about built behavior:\n{}",
        found.join("\n")
    );
}
