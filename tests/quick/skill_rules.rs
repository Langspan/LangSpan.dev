use std::process::Command;

/// The lines in the tracked files under `paths` that match `pattern`.
fn grep(pattern: &str, paths: &[&str]) -> String {
    let mut git = Command::new("git");
    git.current_dir(env!("CARGO_MANIFEST_DIR"));
    let found = git
        .args(["grep", "-nE", pattern, "--"])
        .args(paths)
        .output()
        .unwrap();
    assert!(
        found.status.code().is_some_and(|code| code < 2),
        "{found:?}"
    );
    String::from_utf8_lossy(&found.stdout).into_owned()
}

/// A skill gives its reason; a word in capitals gives none.
#[test]
fn skills_do_not_shout() {
    let found = grep(
        r"^([^`]*`[^`]*`)*[^`]*\b(NEVER|IMPORTANT|MUST|ALWAYS|CRITICAL)\b",
        &[".agents/skills/*.md"],
    );
    assert_eq!(found, "");
}

/// A line of a diagnosis is deleted before the commit (skill
/// `defect-diagnosis`).
#[test]
fn no_diagnostic_tag_is_committed() {
    let left_out = [".", ":!.agents/skills", ":!docs/evidence"];
    assert_eq!(grep(r"\[DIAG-[0-9a-fA-F]+\]", &left_out), "");
}
