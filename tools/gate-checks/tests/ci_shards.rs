#![cfg(unix)]

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const BINARY: &str = env!("CARGO_BIN_EXE_gate-checks");

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the repository root")
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Scratch {
    fn new(name: &str) -> Scratch {
        let root = std::env::temp_dir().join(format!("ci-shards-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("make the scratch directory");
        Scratch(root)
    }

    fn write(&self, rel: &str, text: &str) {
        let full = self.0.join(rel);
        std::fs::create_dir_all(full.parent().expect("a parent")).expect("make the parent");
        std::fs::write(full, text).expect("write the file");
    }
}

fn ci_shards(args: &[&str], stdin: Option<&str>) -> Output {
    let mut child = Command::new(BINARY)
        .arg("ci-shards")
        .args(args)
        .current_dir(repo_root())
        .env_remove("LANGSPAN_GATE_CHECKS_POLICY")
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run gate-checks ci-shards");
    if let Some(text) = stdin {
        child
            .stdin
            .take()
            .expect("a stdin pipe")
            .write_all(text.as_bytes())
            .expect("write stdin");
    }
    child.wait_with_output().expect("wait for gate-checks")
}

fn stdout(out: &Output) -> String {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout.clone()).expect("UTF-8 stdout")
}

#[derive(Debug)]
struct Selection {
    mode: String,
    targets: Vec<String>,
    cargo_args: Vec<String>,
    filter: String,
    reason: String,
}

fn strings(value: &serde_json::Value) -> Vec<String> {
    value
        .as_array()
        .expect("a list")
        .iter()
        .map(|v| v.as_str().expect("a string").to_string())
        .collect()
}

fn parse(text: &str) -> Selection {
    assert!(
        text.ends_with('\n') && text.lines().count() == 1,
        "{text:?}"
    );
    let value: serde_json::Value = serde_json::from_str(text).expect("JSON");
    let keys: Vec<&String> = value.as_object().expect("an object").keys().collect();
    assert_eq!(
        keys,
        ["cargo_args", "filter", "mode", "reason", "targets"],
        "{text}"
    );
    Selection {
        mode: value["mode"].as_str().expect("mode").into(),
        targets: strings(&value["targets"]),
        cargo_args: strings(&value["cargo_args"]),
        filter: value["filter"].as_str().expect("filter").into(),
        reason: value["reason"].as_str().expect("reason").into(),
    }
}

fn select(event: &str, paths: &[&str], root: Option<&Path>) -> Selection {
    let mut args = vec!["select".to_string(), "--event".into(), event.into()];
    if let Some(root) = root {
        args.push("--root".into());
        args.push(root.to_string_lossy().into_owned());
    }
    args.extend(paths.iter().map(|p| p.to_string()));
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    parse(&stdout(&ci_shards(&refs, None)))
}

fn assert_full(result: &Selection, label: &str) {
    assert_eq!(result.mode, "full", "{label}: {result:?}");
    assert!(result.targets.is_empty(), "{label}: {result:?}");
    assert!(result.cargo_args.is_empty(), "{label}: {result:?}");
    assert_eq!(result.filter, "", "{label}: {result:?}");
    assert!(result.reason.starts_with("full: "), "{label}: {result:?}");
}

fn readers_of(root: &Path) -> Vec<String> {
    let reads = regex::Regex::new(r#"tests/|"tests"|ls-files|read_dir|WalkDir|walkdir"#)
        .expect("a pattern");
    let mut readers = Vec::new();
    let mut entries: Vec<String> = std::fs::read_dir(root.join("tests"))
        .expect("list tests/")
        .map(|e| {
            e.expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    entries.sort();
    for entry in entries {
        let Some(name) = entry.strip_suffix(".rs") else {
            continue;
        };
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            continue;
        }
        let mut sources = vec![root.join("tests").join(&entry)];
        let mut stack = vec![root.join("tests").join(name)];
        while let Some(dir) = stack.pop() {
            let Ok(list) = std::fs::read_dir(&dir) else {
                continue;
            };
            for item in list {
                let path = item.expect("an entry").path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    sources.push(path);
                }
            }
        }
        if sources.iter().any(|source| {
            reads.is_match(&String::from_utf8_lossy(
                &std::fs::read(source).expect("read a test source"),
            ))
        }) {
            readers.push(format!("langspan::{name}"));
        }
    }
    readers
}

#[test]
fn events_other_than_a_pull_request_always_select_the_full_suite() {
    let root = repo_root();
    for event in [
        "merge_group",
        "push",
        "promotion",
        "schedule",
        "workflow_dispatch",
        "",
        "unknown",
    ] {
        let result = select(event, &["tests/windows_coordinator.rs"], Some(&root));
        assert_full(&result, event);
        let label = if event.is_empty() { "unknown" } else { event };
        assert_eq!(
            result.reason,
            format!("full: event '{label}' always runs the full suite")
        );
    }
}

#[test]
fn fallback_paths_always_select_the_full_suite() {
    let root = repo_root();
    for path in [
        "Cargo.toml",
        "Cargo.lock",
        "rust-toolchain.toml",
        ".cargo/config.toml",
        ".config/nextest.toml",
        "build.rs",
        "crates/langspan-core/Cargo.toml",
        "crates/langspan-core/src/lib.rs",
        "crates/langspan-core/tests/core/briefing.rs",
        "crates/langspan-graph/src/lib.rs",
        "crates/langspan-windows/src/lib.rs",
        "src/lib.rs",
        "src/main.rs",
        "src/cli/run.rs",
        "src/cli/skill.md",
        "src/install/guidance.md",
        "tests/support/mod.rs",
        "tests/common/mod.rs",
        "tests/fixtures/nextest/junit-retries.xml",
        "tests/golden/briefing/briefing.txt",
        "tests/live/claude_headless.rs",
        ".github/workflows/check.yml",
        "tools/gate-checks/src/hosted/ci_shards.rs",
        "scripts/ci-changes.sh",
        ".langspan/promotion.json",
        ".langspan/dispatch.md",
        "docs/evidence/demo/trace.json",
        "unmapped_root_file.txt",
        "docs/roadmap.md",
        "docs/usage.md",
        "docs/security/threat-model.md",
        "AGENTS.md",
        "README.md",
        "CHANGELOG.md",
        ".agents/skills/delivery-engineering/SKILL.md",
    ] {
        for event in ["pull_request", "merge_group"] {
            assert_full(
                &select(event, &[path], Some(&root)),
                &format!("{event} {path}"),
            );
        }
    }
}

#[test]
fn no_changed_paths_select_the_full_suite() {
    let root = repo_root();
    for event in ["pull_request", "merge_group"] {
        assert_full(&select(event, &[], Some(&root)), event);
    }
    assert_eq!(
        select("pull_request", &[], Some(&root)).reason,
        "full: no changed paths resolved; falling back to the full suite"
    );
}

#[test]
fn a_deleted_test_file_selects_the_full_suite() {
    let result = select(
        "pull_request",
        &["tests/nonexistent_deleted_target.rs"],
        Some(&repo_root()),
    );
    assert_full(&result, "deleted");
    assert_eq!(
        result.reason,
        "full: test path 'tests/nonexistent_deleted_target.rs' cannot be mapped safely; falling back to the full suite"
    );
}

#[test]
fn one_integration_test_selects_its_target_the_readers_and_ratchets() {
    let root = repo_root();
    let result = select(
        "pull_request",
        &["tests/windows_coordinator.rs"],
        Some(&root),
    );
    assert_eq!(result.mode, "selected", "{result:?}");
    let readers = readers_of(&root);
    assert!(readers.contains(&"langspan::ci_workflows".to_string()));
    assert!(readers.contains(&"langspan::engineering_knowledge".to_string()));
    let mut expected: Vec<String> = readers;
    expected.push("langspan::windows_coordinator".into());
    expected.push("langspan::ratchets".into());
    expected.sort();
    expected.dedup();
    assert_eq!(result.targets, expected);
    let mut cargo_args = vec!["--bin".to_string(), "langspan".to_string()];
    for target in &expected {
        cargo_args.push("--test".into());
        cargo_args.push(target.trim_start_matches("langspan::").into());
    }
    assert_eq!(result.cargo_args, cargo_args);
    let filter: Vec<String> = expected
        .iter()
        .map(|t| format!("binary_id(={t})"))
        .collect();
    assert_eq!(result.filter, filter.join(" | "));
    assert!(
        result
            .filter
            .contains("binary_id(=langspan::windows_coordinator)")
    );
    assert!(result.filter.contains("binary_id(=langspan::ratchets)"));
    assert_eq!(
        result.reason,
        format!(
            "selected {} target(s) for a test-only diff, readers of the test tree included",
            expected.len()
        )
    );
}

#[test]
fn no_repository_root_selects_the_full_suite() {
    let result = select("pull_request", &["tests/windows_coordinator.rs"], None);
    assert_full(&result, "no root");
    assert_eq!(
        result.reason,
        "full: no repository root to find the targets that read tests"
    );
}

#[test]
fn an_integration_test_submodule_maps_to_its_parent_target() {
    let result = select(
        "pull_request",
        &["tests/land/land_gate_ci/contracts.rs"],
        Some(&repo_root()),
    );
    assert_eq!(result.mode, "selected", "{result:?}");
    assert!(result.targets.contains(&"langspan::land".to_string()));
    assert!(result.targets.contains(&"langspan::ratchets".to_string()));
    let orphan = select(
        "pull_request",
        &["tests/no_such_parent/contracts.rs"],
        Some(&repo_root()),
    );
    assert_full(&orphan, "orphan submodule");
}

#[test]
fn a_graph_integration_test_maps_to_the_graph_package_and_ratchets() {
    let result = select(
        "pull_request",
        &["crates/langspan-graph/tests/languages/calls.rs"],
        Some(&repo_root()),
    );
    assert_eq!(result.mode, "selected", "{result:?}");
    assert!(
        result
            .targets
            .contains(&"langspan-graph::languages".to_string())
    );
    assert!(result.targets.contains(&"langspan::ratchets".to_string()));
    assert!(
        result
            .filter
            .contains("binary_id(=langspan-graph::languages)")
    );
    assert_eq!(
        result.targets.last().map(String::as_str),
        Some("langspan-graph::languages")
    );
}

#[test]
fn a_test_change_mixed_with_any_fallback_path_selects_the_full_suite() {
    for extra in ["src/lib.rs", "docs/roadmap.md"] {
        let result = select(
            "pull_request",
            &["tests/windows_coordinator.rs", extra],
            Some(&repo_root()),
        );
        assert_full(&result, extra);
        assert!(result.reason.contains(extra), "{result:?}");
    }
}

#[test]
fn a_target_that_reads_the_test_tree_runs_with_any_test_change() {
    let tree = Scratch::new("readers");
    tree.write("tests/plain.rs", "#[test] fn t() {}\n");
    tree.write("tests/other.rs", "#[test] fn o() {}\n");
    tree.write("tests/walker.rs", "mod scan;\n");
    tree.write(
        "tests/walker/scan.rs",
        "fn f() { let _ = std::fs::read_dir(\"tests\"); }\n",
    );
    tree.write("tests/naming.rs", "const P: &str = \"tests/plain.rs\";\n");
    let result = select("pull_request", &["tests/plain.rs"], Some(&tree.0));
    assert_eq!(result.mode, "selected", "{result:?}");
    assert_eq!(
        result.targets,
        [
            "langspan::naming",
            "langspan::plain",
            "langspan::ratchets",
            "langspan::walker"
        ]
    );
    assert!(!result.targets.contains(&"langspan::other".to_string()));
    assert_eq!(
        result.cargo_args,
        [
            "--bin", "langspan", "--test", "naming", "--test", "plain", "--test", "ratchets",
            "--test", "walker"
        ]
    );
}

fn git(cwd: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn commit_files(repo: &Path, files: &[(&str, &str)], message: &str) -> String {
    for (rel, content) in files {
        let full = repo.join(rel);
        std::fs::create_dir_all(full.parent().expect("a parent")).expect("make the parent");
        std::fs::write(full, content).expect("write the file");
    }
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", message]);
    git(repo, &["rev-parse", "HEAD"])
}

fn select_range(event: &str, repo: &Path, from: &str, to: &str) -> Selection {
    let repo = repo.to_string_lossy();
    parse(&stdout(&ci_shards(
        &[
            "select", "--event", event, "--root", &repo, "--from", from, "--to", to,
        ],
        None,
    )))
}

#[test]
fn a_merge_group_never_selects_less_than_the_pull_request() {
    type Diff<'a> = (
        &'a str,
        &'a [(&'a str, &'a str)],
        &'a [(&'a str, &'a str)],
        &'a str,
    );
    let diffs: [Diff; 10] = [
        (
            "single integration test",
            &[("tests/adopt.rs", "// edit\n")],
            &[],
            "selected",
        ),
        (
            "test submodule",
            &[("tests/land_gate_ci/contracts.rs", "// edit\n")],
            &[],
            "selected",
        ),
        (
            "docs only",
            &[("docs/roadmap.md", "# Roadmap\n")],
            &[],
            "full",
        ),
        (
            "agent knowledge doc",
            &[("AGENTS.md", "# Agents\n")],
            &[],
            "full",
        ),
        (
            "production source",
            &[("src/cli/run.rs", "fn main() {}\n")],
            &[],
            "full",
        ),
        (
            "shared support",
            &[("tests/support/mod.rs", "pub fn x() {}\n")],
            &[],
            "full",
        ),
        (
            "workspace manifest",
            &[("Cargo.toml", "[package]\n")],
            &[],
            "full",
        ),
        (
            "core crate",
            &[("crates/langspan-core/src/lib.rs", "pub fn f() {}\n")],
            &[],
            "full",
        ),
        (
            "workflow change",
            &[(".github/workflows/check.yml", "name: ci\n")],
            &[],
            "full",
        ),
        (
            "shared support renamed into a test directory",
            &[],
            &[("tests/support/mod.rs", "tests/adopt/helpers.rs")],
            "full",
        ),
    ];
    let outer = Scratch::new("parity");
    let repo = outer.0.join("repo");
    let scripts = outer.0.join("scripts");
    std::fs::create_dir_all(&repo).expect("make the repository");
    std::fs::create_dir_all(&scripts).expect("make the scripts directory");
    std::fs::copy(
        repo_root().join("scripts/ci-changes.sh"),
        scripts.join("ci-changes.sh"),
    )
    .expect("copy ci-changes.sh");
    std::fs::write(
        scripts.join("gate-checks.sh"),
        "exec \"$CI_SHARDS_TEST_BINARY\" \"$@\"\n",
    )
    .expect("write the gate-checks.sh stand-in");
    git(&repo, &["init", "-q"]);
    let base = commit_files(
        &repo,
        &[
            ("Cargo.toml", "[workspace]\n"),
            ("src/lib.rs", "pub fn lib() {}\n"),
            ("src/cli/run.rs", "pub fn run() {}\n"),
            ("crates/langspan-core/src/lib.rs", "pub fn core() {}\n"),
            ("tests/adopt.rs", "#[test] fn t() {}\n"),
            ("tests/land_gate_ci.rs", "mod contracts;\n"),
            ("tests/land_gate_ci/contracts.rs", "#[test] fn c() {}\n"),
            ("tests/support/mod.rs", "pub fn helper() {}\n"),
            ("docs/roadmap.md", "# Base\n"),
            ("AGENTS.md", "# Base\n"),
            (".github/workflows/check.yml", "name: base\n"),
        ],
        "base",
    );
    for (label, changes, renames, expected_pr) in diffs {
        git(&repo, &["checkout", "-q", "-f", &base]);
        let head = if renames.is_empty() {
            commit_files(&repo, changes, label)
        } else {
            for (old, new) in renames {
                std::fs::create_dir_all(repo.join(new).parent().expect("a parent"))
                    .expect("make the parent");
                git(&repo, &["mv", old, new]);
            }
            git(&repo, &["commit", "-q", "-m", label]);
            git(&repo, &["rev-parse", "HEAD"])
        };
        let pr = select_range("pull_request", &repo, &base, &head);
        let mg = select_range("merge_group", &repo, &base, &head);
        assert_eq!(pr.mode, expected_pr, "{label}: {pr:?}");
        assert_full(&mg, label);

        let mut outputs = BTreeMap::new();
        for event in ["pull_request", "merge_group"] {
            let out_file = outer.0.join(format!("out-{event}"));
            let summary_file = outer.0.join(format!("summary-{event}"));
            let _ = std::fs::remove_file(&out_file);
            let _ = std::fs::remove_file(&summary_file);
            let res = Command::new("bash")
                .arg(scripts.join("ci-changes.sh"))
                .current_dir(&repo)
                .env("EVENT", event)
                .env("BEFORE", &base)
                .env("BASE_SHA", &base)
                .env("HEAD_SHA", &head)
                .env("GITHUB_OUTPUT", &out_file)
                .env("GITHUB_STEP_SUMMARY", &summary_file)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("CI_SHARDS_TEST_BINARY", BINARY)
                .output()
                .expect("run ci-changes.sh");
            assert!(
                res.status.success(),
                "{label} {event}: {}",
                String::from_utf8_lossy(&res.stderr)
            );
            let parsed: BTreeMap<String, String> = std::fs::read_to_string(&out_file)
                .expect("read GITHUB_OUTPUT")
                .lines()
                .filter_map(|line| line.split_once('='))
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
            let summary = std::fs::read_to_string(&summary_file).expect("read the summary");
            assert!(summary.contains("Test selection"), "{label} {event}");
            outputs.insert(event, parsed);
        }
        let pr_out = &outputs["pull_request"];
        let mg_out = &outputs["merge_group"];
        assert_eq!(pr_out["select_mode"], expected_pr, "{label}");
        assert_eq!(pr_out["select_targets"], pr.cargo_args.join(" "), "{label}");
        assert_eq!(pr_out["select_filter"], pr.filter, "{label}");
        assert_eq!(pr_out["select_reason"], pr.reason, "{label}");
        assert_eq!(mg_out["select_mode"], "full", "{label}");
        assert_eq!(mg_out["select_targets"], "", "{label}");
        assert_eq!(
            mg_out["select_reason"], "full: event 'merge_group' always runs the full suite",
            "{label}"
        );
    }
}

#[test]
fn control_characters_cannot_forge_a_github_output_line() {
    let out = stdout(&ci_shards(
        &[
            "select",
            "--event",
            "pull_request",
            "--format",
            "github",
            "bad\nselect_mode=selected`file",
        ],
        None,
    ));
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 4, "{out}");
    assert_eq!(
        lines,
        [
            "select_mode=full",
            "select_targets=",
            "select_filter=",
            "select_reason=full: no repository root to find the targets that read tests",
        ]
    );
    let root = repo_root();
    let out = stdout(&ci_shards(
        &[
            "select",
            "--event",
            "pull_request",
            "--root",
            &root.to_string_lossy(),
            "--format",
            "github",
            "bad\nselect_mode=selected`file",
        ],
        None,
    ));
    assert_eq!(
        out,
        "select_mode=full\nselect_targets=\nselect_filter=\nselect_reason=full: invalid or unsafe path 'bad select_mode=selected file' requires the full suite\n"
    );
}

#[test]
fn a_bad_git_range_selects_the_full_suite() {
    let root = repo_root();
    let result = select_range(
        "pull_request",
        &root,
        "0000000000000000000000000000000000000000",
        "HEAD",
    );
    assert_full(&result, "bad range");
    assert_eq!(
        result.reason,
        "full: git diff failed; falling back to the full suite"
    );
    let half = parse(&stdout(&ci_shards(
        &[
            "select",
            "--event",
            "pull_request",
            "--root",
            &root.to_string_lossy(),
            "--from",
            "HEAD",
        ],
        None,
    )));
    assert_eq!(
        half.reason,
        "full: incomplete git diff range; falling back to the full suite"
    );
}

#[test]
fn changed_paths_can_come_from_stdin_or_a_file() {
    let root = repo_root();
    let root = root.to_string_lossy();
    let piped = stdout(&ci_shards(
        &[
            "select",
            "--event",
            "pull_request",
            "--root",
            &root,
            "--format",
            "github",
            "--paths-file",
            "-",
        ],
        Some("tests/windows_coordinator.rs\n\n  \n"),
    ));
    let direct = select(
        "pull_request",
        &["tests/windows_coordinator.rs"],
        Some(Path::new(&*root)),
    );
    assert_eq!(
        piped,
        format!(
            "select_mode=selected\nselect_targets={}\nselect_filter={}\nselect_reason={}\n",
            direct.cargo_args.join(" "),
            direct.filter,
            direct.reason
        )
    );
    let tree = Scratch::new("paths-file");
    tree.write(
        "paths.txt",
        "./tests/windows_coordinator.rs\r\nsrc/lib.rs\n",
    );
    let listed = tree.0.join("paths.txt");
    let from_file = parse(&stdout(&ci_shards(
        &[
            "select",
            "--event",
            "pull_request",
            "--root",
            &root,
            "--paths-file",
            &listed.to_string_lossy(),
        ],
        None,
    )));
    assert_eq!(
        from_file.reason,
        "full: fallback path 'src/lib.rs' requires the full suite"
    );
    let missing = parse(&stdout(&ci_shards(
        &[
            "select",
            "--event",
            "pull_request",
            "--root",
            &root,
            "--paths-file",
            "/nonexistent/paths.txt",
        ],
        None,
    )));
    assert_eq!(
        missing.reason,
        "full: could not read changed paths; falling back to the full suite"
    );
}

#[test]
fn the_json_form_matches_python_json_dumps_byte_for_byte() {
    let tree = Scratch::new("json");
    tree.write("tests/plain.rs", "#[test] fn t() {}\n");
    let out = stdout(&ci_shards(
        &[
            "select",
            "--event",
            "pull_request",
            "--root",
            &tree.0.to_string_lossy(),
            "tests/plain.rs",
        ],
        None,
    ));
    assert_eq!(
        out,
        "{\"cargo_args\": [\"--bin\", \"langspan\", \"--test\", \"plain\", \"--test\", \"ratchets\"], \"filter\": \"binary_id(=langspan::plain) | binary_id(=langspan::ratchets)\", \"mode\": \"selected\", \"reason\": \"selected 2 target(s) for a test-only diff, readers of the test tree included\", \"targets\": [\"langspan::plain\", \"langspan::ratchets\"]}\n"
    );
    let out = stdout(&ci_shards(
        &[
            "select",
            "--event",
            "pull_request",
            "--root",
            &tree.0.to_string_lossy(),
            "docs/\u{fc}\"\\\u{1f600}.md",
        ],
        None,
    ));
    assert_eq!(
        out,
        "{\"cargo_args\": [], \"filter\": \"\", \"mode\": \"full\", \"reason\": \"full: invalid or unsafe path 'docs/\\u00fc\\\"\\\\\\ud83d\\ude00.md' requires the full suite\", \"targets\": []}\n"
    );
}

fn nextest_list(binaries: &[(&str, &[(&str, bool)])]) -> String {
    let mut suites = serde_json::Map::new();
    for (binary, tests) in binaries {
        let mut cases = serde_json::Map::new();
        for (test, matches) in *tests {
            let status = if *matches {
                serde_json::json!({"status": "matches"})
            } else {
                serde_json::json!({"status": "mismatch", "reason": "ignored"})
            };
            cases.insert(
                (*test).into(),
                serde_json::json!({"kind": "test", "filter-match": status}),
            );
        }
        suites.insert(
            (*binary).into(),
            serde_json::json!({"binary-id": binary, "testcases": cases}),
        );
    }
    serde_json::json!({"rust-suites": suites}).to_string()
}

#[test]
fn count_prints_how_many_tests_a_list_selects() {
    let tree = Scratch::new("count");
    tree.write(
        "list.json",
        &nextest_list(&[
            ("langspan::a", &[("x", true), ("y", true), ("z", false)]),
            ("langspan::b", &[("only_ignored", false)]),
            ("langspan", &[("m::tests::t", true)]),
        ]),
    );
    let list = tree.0.join("list.json");
    assert_eq!(
        stdout(&ci_shards(&["count", &list.to_string_lossy()], None)),
        "3\n"
    );
    tree.write("empty.json", "{\"rust-suites\": {}}");
    assert_eq!(
        stdout(&ci_shards(
            &["count", &tree.0.join("empty.json").to_string_lossy()],
            None
        )),
        "0\n"
    );
    for (body, why) in [
        ("{}", "KeyError('rust-suites')"),
        (
            "[]",
            "TypeError('list indices must be integers or slices, not str')",
        ),
        ("{\"rust-suites\": {\"a\": {}}}", "KeyError('testcases')"),
        (
            "{\"rust-suites\": []}",
            "AttributeError(\"'list' object has no attribute 'items'\")",
        ),
    ] {
        tree.write("bad.json", body);
        let bad = tree.0.join("bad.json");
        let out = ci_shards(&["count", &bad.to_string_lossy()], None);
        assert_eq!(out.status.code(), Some(2), "{body}");
        assert_eq!(
            String::from_utf8_lossy(&out.stderr),
            format!(
                "ci-shards: {} is not `cargo nextest list --message-format json` output: {why}\n",
                bad.display()
            )
        );
        assert!(out.stdout.is_empty());
    }
    tree.write(
        "bad.json",
        &nextest_list(&[("langspan::a", &[("x(y)", true)])]),
    );
    let out = ci_shards(&["count", &tree.0.join("bad.json").to_string_lossy()], None);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "ci-shards: the test name 'x(y)' has a character a nextest filterset can't hold unquoted\n"
    );
}

#[test]
fn assign_reads_the_times_file_of_the_policy_tree_by_default() {
    let tree = Scratch::new("policy");
    tree.write(
        "scripts/ci-test-times.tsv",
        "linux\tlangspan::a\tslow\t40.0\t1\nlinux\tlangspan::a\t*\t2.0\t2\n",
    );
    tree.write(
        "list.json",
        &nextest_list(&[("langspan::a", &[("slow", true), ("p", true), ("q", true)])]),
    );
    let assign = |platform: &str, shard: &str| {
        Command::new(BINARY)
            .args([
                "ci-shards",
                "assign",
                "--platform",
                platform,
                "--shard",
                shard,
            ])
            .arg(tree.0.join("list.json"))
            .env("LANGSPAN_GATE_CHECKS_POLICY", &tree.0)
            .current_dir("/")
            .output()
            .expect("run gate-checks ci-shards")
    };
    assert_eq!(
        stdout(&assign("linux", "1/2")),
        "1\n(binary_id(=langspan::a) & test(=slow))\n"
    );
    assert_eq!(
        stdout(&assign("linux", "2/2")),
        "2\n(binary_id(=langspan::a) & not (test(=slow)))\n"
    );
    let out = assign("macos", "1/2");
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        format!(
            "ci-shards: {} has no macos times; record them from a full run's JUnit reports (see its header)\n",
            tree.0.join("scripts/ci-test-times.tsv").display()
        )
    );
}

#[test]
fn a_usage_error_exits_2_without_output() {
    for args in [
        &[][..],
        &["nope"],
        &["assign", "--platform", "linux", "list.json"],
        &[
            "assign",
            "--platform",
            "windows",
            "--shard",
            "1/2",
            "list.json",
        ],
        &["balance", "--platform", "linux", "--shards", "x"],
        &["record", "--platform", "linux"],
        &["select"],
        &["select", "--event", "push", "--format", "yaml"],
        &["count", "a.json", "b.json"],
    ] {
        let out = ci_shards(args, None);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.starts_with("usage: gate-checks ci-shards"), "{err}");
        assert!(err.contains("error: "), "{err}");
    }
}

#[test]
fn record_and_balance_exit_non_zero_on_bad_input() {
    let tree = Scratch::new("bad-input");
    let times = tree.0.join("times.tsv");
    let times_arg = times.to_string_lossy().into_owned();
    let run = |args: &[&str]| {
        let mut full = vec!["--times", times_arg.as_str()];
        full.extend_from_slice(args);
        ci_shards(&full, None)
    };
    tree.write("garbled.xml", "<testsuites><testsuite name=\"a\">");
    tree.write("empty.xml", "<testsuites/>");
    tree.write(
        "bad-name.xml",
        "<testsuites><testsuite name=\"a b\"><testcase name=\"x\" time=\"1\"/></testsuite></testsuites>",
    );
    for (report, code, message) in [
        ("garbled.xml", 1, None),
        (
            "empty.xml",
            2,
            Some("ci-shards: the JUnit reports hold no tests\n"),
        ),
        (
            "bad-name.xml",
            2,
            Some(
                "ci-shards: the binary id 'a b' has a character a nextest filterset can't hold unquoted\n",
            ),
        ),
        ("missing.xml", 2, None),
    ] {
        let path = tree.0.join(report);
        let out = run(&["record", "--platform", "linux", &path.to_string_lossy()]);
        assert_eq!(out.status.code(), Some(code), "{report}");
        if let Some(message) = message {
            assert_eq!(String::from_utf8_lossy(&out.stderr), message);
        }
        assert!(!times.exists(), "{report} wrote the times file");
    }
    let out = run(&["balance", "--platform", "linux", "--shards", "2"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .starts_with(&format!("ci-shards: can't read {}", times.display())),
        "{out:?}"
    );
    tree.write("times.tsv", "linux\tlangspan::a\t*\tslow\t1\n");
    let out = run(&["balance", "--platform", "linux", "--shards", "2"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        format!(
            "ci-shards: {}:1: expected platform, binary, test, seconds and tests separated by tabs\n",
            times.display()
        )
    );
    tree.write("times.tsv", "windows\tlangspan::a\t*\t1.0\t1\n");
    let out = run(&["balance", "--platform", "linux", "--shards", "2"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("unknown platform 'windows'"),
        "{out:?}"
    );
}
