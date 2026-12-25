#![cfg(unix)]
//! The Homebrew formula (issue #84). scripts/homebrew-formula.sh runs here
//! under sh, because the release workflow runs that script to write the
//! tap's formula: each platform's archive URL and SHA-256 come from the
//! release's SHA256SUMS, and an incomplete file writes no formula. The
//! release job that commits it is checked for its order and token scope.

use crate::support;

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

const TARGETS: [&str; 4] = [
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
    "aarch64-unknown-linux-gnu",
    "x86_64-unknown-linux-gnu",
];

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// A distinct SHA-256 for each target, so a swapped pair is caught.
fn digest(index: usize) -> String {
    format!("{index:x}").repeat(64)
}

/// A SHA256SUMS file for `tag` with the archives of `targets` and an SBOM.
fn sums(name: &str, tag: &str, targets: &[&str]) -> PathBuf {
    let dir = support::scratch_dir(&format!("brew-{name}"));
    fs::create_dir_all(&dir).unwrap();
    let mut text = String::new();
    for target in targets {
        let index = TARGETS.iter().position(|t| t == target).unwrap() + 1;
        text.push_str(&format!(
            "{}  langspan-{tag}-{target}.tar.gz\n",
            digest(index)
        ));
    }
    text.push_str(&format!(
        "{}  langspan-{tag}-x86_64-apple-darwin.cdx.json\n",
        digest(9)
    ));
    let path = dir.join("SHA256SUMS");
    fs::write(&path, text).unwrap();
    path
}

fn formula(tag: &str, sums: &Path) -> Output {
    let output = Command::new("sh")
        .arg(root().join("scripts/homebrew-formula.sh"))
        .arg(tag)
        .arg(sums)
        .output()
        .unwrap();
    if let Some(dir) = sums.parent() {
        let _ = fs::remove_dir_all(dir);
    }
    output
}

#[test]
fn each_platform_gets_its_own_archive_and_checksum() {
    let output = formula("v1.2.3", &sums("full", "v1.2.3", &TARGETS));
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let blocks: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|l| l.starts_with("on_"))
        .collect();
    assert_eq!(
        blocks,
        [
            "on_macos do",
            "on_arm do",
            "on_intel do",
            "on_linux do",
            "on_arm do",
            "on_intel do"
        ]
    );
    let mut previous = 0;
    for (i, target) in TARGETS.iter().enumerate() {
        let url = format!(
            "url \"https://github.com/Langspan/LangSpan.dev/releases/download/v1.2.3/langspan-v1.2.3-{target}.tar.gz\""
        );
        let at = lines
            .iter()
            .position(|line| *line == url)
            .unwrap_or_else(|| panic!("no {url} in\n{text}"));
        assert!(at > previous, "{target} is out of order in\n{text}");
        previous = at;
        let sha = format!("sha256 \"{}\"", digest(i + 1));
        assert_eq!(lines.get(at + 1), Some(&sha.as_str()), "{target}");
    }
    let started = lines
        .iter()
        .position(|line| *line == "quiet_system \"./langspan\", \"--version\"");
    let installed = lines
        .iter()
        .position(|line| *line == "bin.install \"langspan\"");
    assert_eq!(
        started.map(|at| at + 1),
        installed,
        "macOS scans it before it is in place: {text}"
    );
    assert!(installed.is_some());
    assert!(text.contains("To connect your coding agents, run: langspan setup"));
    assert!(text.contains("shell_output(\"#{bin}/langspan --version\")"));
    assert!(text.contains("\"langspan #{version}\""));
    assert!(!text.contains("cdx.json"), "an SBOM is not an archive");
}

#[test]
fn a_missing_or_malformed_archive_checksum_writes_no_formula() {
    let output = formula("v1.2.3", &sums("missing", "v1.2.3", &TARGETS[..3]));
    assert!(!output.status.success());
    assert!(
        output.stdout.is_empty(),
        "printed a formula without every archive"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("x86_64-unknown-linux-gnu"), "{stderr}");

    let output = formula("v1.2.4", &sums("other", "v1.2.3", &TARGETS));
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());

    let path = sums("short", "v1.2.3", &TARGETS);
    let text = fs::read_to_string(&path)
        .unwrap()
        .replacen(&digest(1), "abc", 1);
    fs::write(&path, text).unwrap();
    let output = formula("v1.2.3", &path);
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
}

#[test]
fn only_a_release_tag_is_accepted() {
    for tag in ["1.2.3", "v1.2", "v1.2.3\"; system \"id", "main"] {
        let output = formula(tag, &sums("tag", tag, &TARGETS));
        assert_eq!(output.status.code(), Some(2), "{tag}: {output:?}");
        assert!(output.stdout.is_empty(), "{tag}");
    }
}

/// The text of one job in release.yml: from `  id:` to the next job.
fn job(id: &str) -> String {
    let text = fs::read_to_string(root().join(".github/workflows/release.yml")).unwrap();
    let header = format!("  {id}:");
    let mut lines = text.lines().skip_while(|line| *line != header);
    let first = lines.next().unwrap_or_else(|| panic!("no job {id}"));
    std::iter::once(first)
        .chain(lines.take_while(|line| line.is_empty() || line.starts_with("   ")))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn the_tap_is_updated_only_after_verification_with_a_token_for_the_tap_alone() {
    let tap = job("homebrew-tap");
    assert!(
        tap.contains("needs: [release-please, verify-published]"),
        "{tap}"
    );
    assert!(tap.contains("repositories: homebrew-tap\n"), "{tap}");
    let scopes: Vec<_> = tap
        .lines()
        .filter(|line| line.trim_start().starts_with("permission-"))
        .map(str::trim)
        .collect();
    assert_eq!(
        scopes,
        ["permission-contents: write # commit Formula/langspan.rb"]
    );
    assert!(tap.contains("contents: read") && tap.contains("attestations: read"));
    assert!(!tap.contains("id-token") && !tap.contains("GH_TOKEN: ${{ secrets"));
    let verify = tap.find("gh attestation verify \"$archive\"").unwrap();
    let write = tap.find("scripts/homebrew-formula.sh \"$TAG\"").unwrap();
    let token = tap.find("create-github-app-token").unwrap();
    assert!(tap.find("sha256sum -c archives").unwrap() < verify);
    assert!(verify < write && write < token, "{tap}");
}
