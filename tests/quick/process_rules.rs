use std::fs;
use std::path::Path;
use std::process::Command;

fn read(rel: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(rel))
        .unwrap_or_else(|e| panic!("cannot read {rel}: {e}"))
}

fn manifests() -> Vec<String> {
    let mut paths = vec!["Cargo.toml".to_string(), "fuzz/Cargo.toml".to_string()];
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("crates");
    let mut names: Vec<_> = fs::read_dir(crates)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    for name in names {
        let rel = format!("crates/{name}/Cargo.toml");
        if Path::new(env!("CARGO_MANIFEST_DIR")).join(&rel).is_file() {
            paths.push(rel);
        }
    }
    paths
}

fn dependency_names(manifest: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut in_table = false;
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            let header = line.trim_matches(|c| c == '[' || c == ']');
            if let Some((table, name)) = header.rsplit_once("dependencies.") {
                if table.is_empty() || table.ends_with('.') || table.ends_with('-') {
                    names.push(name.trim_matches('"').to_string());
                }
                in_table = false;
            } else {
                in_table = header.ends_with("dependencies");
            }
            continue;
        }
        if !in_table || line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((left, _)) = line.split_once('=') else {
            continue;
        };
        let key = left
            .split('.')
            .next()
            .unwrap_or("")
            .trim()
            .trim_matches('"');
        if !key.is_empty()
            && key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            names.push(key.to_string());
        }
    }
    names
}

fn unlisted_dependencies(manifest: &str, list: &str, local: &[&str]) -> Vec<String> {
    dependency_names(manifest)
        .into_iter()
        .filter(|name| !local.contains(&name.as_str()))
        .filter(|name| {
            !list.lines().any(|line| {
                line.strip_prefix('|')
                    .and_then(|row| row.split('|').next())
                    .is_some_and(|cell| cell.contains(&format!("`{name}`")))
            })
        })
        .collect()
}

#[test]
fn every_direct_dependency_has_a_row_in_the_dependency_list() {
    let list = read("docs/dependencies.md");
    let local = ["langspan", "langspan-core", "langspan-graph"];
    let mut missing = Vec::new();
    for manifest in manifests() {
        for name in unlisted_dependencies(&read(&manifest), &list, &local) {
            missing.push(format!("{manifest}: {name}"));
        }
    }
    assert!(
        missing.is_empty(),
        "these dependencies have no row in docs/dependencies.md: {missing:?}. \
         Add a row with its purpose, license, size, why it isn't hand-written \
         and how it would be replaced, or remove the dependency."
    );
}

#[test]
fn a_dependency_without_a_row_is_found() {
    let manifest = "[package]\nname = \"x\"\n\n[dependencies]\nserde = \"1\"\nleftpad = { version = \"1\" }\nwin = { version = \"1\", features = [\n  \"Win32_Foundation\",\n] }\n\n[target.'cfg(unix)'.dependencies]\nrustix.workspace = true\n\n[dev-dependencies.proptest]\nversion = \"1\"\n";
    let list = "| `serde` 1 | x |\n| `proptest` | y | `win` |\nProse naming `rustix`.";
    assert_eq!(
        unlisted_dependencies(manifest, list, &[]),
        ["leftpad", "win", "rustix"]
    );
    assert!(
        unlisted_dependencies(
            manifest,
            "| `serde` `leftpad` `win` `rustix` `proptest` |",
            &[]
        )
        .is_empty()
    );
}

fn dependencies_in_two_rows(list: &str) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    let mut repeated = Vec::new();
    for name in list
        .lines()
        .filter_map(|line| line.strip_prefix('|')?.split('|').next()?.split('`').nth(1))
    {
        if !seen.insert(name.to_string()) {
            repeated.push(name.to_string());
        }
    }
    repeated
}

#[test]
fn each_dependency_has_one_row_in_the_dependency_list() {
    let repeated = dependencies_in_two_rows(&read("docs/dependencies.md"));
    assert!(
        repeated.is_empty(),
        "these dependencies have more than one row in docs/dependencies.md: {repeated:?}. \
         Merge them into one row."
    );
}

#[test]
fn a_dependency_in_two_rows_is_found() {
    let list = "| `vt100` 1 | x |\n| `serde` and `vt100` | `vt100` |\n| `vt100` =1 | z |";
    assert_eq!(dependencies_in_two_rows(list), ["vt100"]);
}

fn toolchain_problem(toolchain: &str) -> Option<String> {
    let channel = toolchain
        .lines()
        .find_map(|line| line.trim().strip_prefix("channel"))
        .map(|rest| rest.trim_start_matches([' ', '=']).trim().trim_matches('"'));
    match channel {
        None => Some("rust-toolchain.toml names no channel".into()),
        Some(c) if c.split('.').count() == 3 && c.split('.').all(|p| p.parse::<u32>().is_ok()) => {
            None
        }
        Some(c) => Some(format!(
            "rust-toolchain.toml's channel {c:?} isn't a pinned release such as \"1.100.0\""
        )),
    }
}

#[test]
fn the_toolchain_is_pinned_and_the_lockfile_is_committed() {
    let problem = toolchain_problem(&read("rust-toolchain.toml"));
    assert!(
        problem.is_none(),
        "{}; pin channel to an exact release in rust-toolchain.toml",
        problem.unwrap_or_default()
    );
    let tracked = Command::new("git")
        .args(["ls-files", "--error-unmatch", "Cargo.lock"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap();
    assert!(
        tracked.status.success(),
        "Cargo.lock isn't committed; commit it so every build uses the same versions"
    );
}

#[test]
fn an_unpinned_toolchain_is_found() {
    assert!(toolchain_problem("[toolchain]\nchannel = \"stable\"\n").is_some());
    assert!(toolchain_problem("[toolchain]\nchannel = \"1.100\"\n").is_some());
    assert!(toolchain_problem("[toolchain]\n").is_some());
    assert_eq!(
        toolchain_problem("[toolchain]\nchannel = \"1.100.0\"\n"),
        None
    );
}

fn nextest_pins(install: &str, config: &str) -> (Option<String>, Option<String>) {
    let script = install
        .lines()
        .find_map(|line| line.trim().strip_prefix("nextest="))
        .map(|v| v.trim_matches('"').to_string());
    let required = config
        .lines()
        .find(|line| line.trim_start().starts_with("nextest-version"))
        .and_then(|line| line.split('"').nth(1))
        .map(str::to_string);
    (script, required)
}

#[test]
fn the_ci_nextest_pin_matches_the_required_nextest_version() {
    let (script, required) = nextest_pins(
        &read("scripts/install-ci-tools.sh"),
        &read(".config/nextest.toml"),
    );
    assert!(
        script.is_some(),
        "scripts/install-ci-tools.sh pins no nextest version"
    );
    assert_eq!(
        script, required,
        "scripts/install-ci-tools.sh and nextest-version in .config/nextest.toml \
         must name the same cargo-nextest version; bump them together"
    );
}

#[test]
fn a_mismatched_nextest_pin_is_found() {
    let config = "nextest-version = { required = \"0.9.152\" }\n";
    let (a, b) = nextest_pins("nextest=0.9.150\n", config);
    assert_ne!(a, b);
    let (a, b) = nextest_pins("nextest=0.9.152\n", config);
    assert_eq!(a, b);
}

fn ungated_live_tests(source: &str) -> usize {
    let lines: Vec<&str> = source.lines().map(str::trim).collect();
    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| **line == "#[test]")
        .filter(|(at, _)| {
            !lines[at + 1..]
                .iter()
                .take_while(|line| line.starts_with("#["))
                .any(|line| line.starts_with("#[ignore"))
        })
        .count()
}

#[test]
fn an_ungated_live_test_is_found() {
    assert_eq!(
        ungated_live_tests("#[test]\nfn a() {}\n#[test]\n#[ignore = \"live\"]\nfn b() {}\n"),
        1
    );
}

#[test]
fn every_live_test_is_ignored_by_default() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/live");
    let mut names: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "rs"))
        .collect();
    names.sort();
    assert!(
        names.len() > 10,
        "only {} live test files were found",
        names.len()
    );
    let ungated: Vec<String> = names
        .iter()
        .filter(|path| ungated_live_tests(&fs::read_to_string(path).unwrap()) > 0)
        .map(|path| path.display().to_string())
        .collect();
    assert!(
        ungated.is_empty(),
        "tests under tests/live call real CLIs, so each #[test] needs an #[ignore = \"reason\"] \
         and an environment-variable guard; add them to: {ungated:?}"
    );
}

fn has_copied_marker(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("adapted from") || lower.contains("copied from")
}

fn notice_lists_with_license(notice: &str, rel: &str) -> bool {
    let license_terms = [
        "license",
        "licence",
        "mit",
        "apache",
        "bsd",
        "isc",
        "cc by",
        "cc0",
        "public domain",
        "mpl",
        "zlib",
    ];
    notice.split("\n\n").any(|paragraph| {
        let lower = paragraph.to_ascii_lowercase();
        paragraph.contains(rel) && license_terms.iter().any(|term| lower.contains(term))
    })
}

fn tracked_code_files(root: &Path) -> Vec<String> {
    let prefixes = ["src/", "crates/", "scripts/", "fuzz/"];
    let exts = [
        ".rs", ".py", ".sh", ".js", ".mjs", ".ts", ".tsx", ".html", ".css",
    ];
    let output = Command::new("git")
        .args(["ls-files", "-z"])
        .current_dir(root)
        .output()
        .expect("git ls-files");
    assert!(output.status.success(), "git ls-files failed");
    let mut files: Vec<String> = String::from_utf8(output.stdout)
        .expect("utf8 paths")
        .split('\0')
        .filter(|path| {
            !path.is_empty()
                && prefixes.iter().any(|p| path.starts_with(p))
                && exts.iter().any(|e| path.ends_with(e))
                && root.join(path).is_file()
        })
        .map(str::to_owned)
        .collect();
    files.sort();
    files
}

#[test]
fn an_unlisted_copied_code_marker_is_found() {
    assert!(has_copied_marker("/* Adapted from upstream (MIT) */"));
    assert!(has_copied_marker("// copied from foo"));
    assert!(!has_copied_marker("fn plain() {}"));
    let notice =
        "src/foo.rs is adapted from Foo under the MIT license.\n\nsrc/bar.rs came from Bar.\n";
    assert!(notice_lists_with_license(notice, "src/foo.rs"));
    assert!(!notice_lists_with_license(notice, "src/bar.rs"));
    assert!(!notice_lists_with_license(notice, "src/baz.rs"));
}

#[test]
fn copied_or_adapted_code_is_listed_in_notice_with_its_license() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let notice = read("NOTICE");
    let self_owned_allowlist: [&str; 0] = [];
    let files = tracked_code_files(root);
    assert!(
        files.len() > 100,
        "only {} tracked code files were scanned",
        files.len()
    );
    let mut missing = Vec::new();
    let mut allowlist_seen = Vec::new();
    for rel in &files {
        let text =
            fs::read_to_string(root.join(rel)).unwrap_or_else(|e| panic!("cannot read {rel}: {e}"));
        if !has_copied_marker(&text) {
            continue;
        }
        if self_owned_allowlist.contains(&rel.as_str()) {
            allowlist_seen.push(rel.as_str());
            continue;
        }
        if !notice_lists_with_license(&notice, rel) {
            missing.push(rel.clone());
        }
    }
    let stale: Vec<&str> = self_owned_allowlist
        .into_iter()
        .filter(|path| !allowlist_seen.contains(path))
        .collect();
    assert!(
        stale.is_empty(),
        "stale entries in self_owned_allowlist in tests/quick/process_rules.rs: {stale:?}; remove them so the allowlist stays shrink-only"
    );
    assert!(
        missing.is_empty(),
        "files carrying a \"copied from\"/\"adapted from\" marker must be listed in NOTICE with their license: {missing:?}. Add each file and its license to NOTICE, or remove the copied code."
    );
}

#[test]
fn test_commands_drop_the_enclosing_agent_identity() {
    let mut command = Command::new("langspan");
    let markers = ["CLAUDECODE", "CODEX_THREAD_ID", "GROK_AGENT", "AI_AGENT"];
    for name in markers.into_iter().chain(["LANGSPAN_TEST_HOST_PID"]) {
        command.env(name, "outside");
    }
    crate::support::no_real_host(&mut command);
    let settings = command
        .get_envs()
        .collect::<std::collections::BTreeMap<_, _>>();
    for name in markers
        .into_iter()
        .chain(crate::support::WHAT_AN_AGENT_SETS)
    {
        assert_eq!(
            settings.get(std::ffi::OsStr::new(name)),
            Some(&None),
            "{name}"
        );
    }
    assert_eq!(
        settings[std::ffi::OsStr::new("LANGSPAN_TEST_HOST_PID")],
        Some(std::ffi::OsStr::new(""))
    );
}

#[test]
fn live_agents_use_normal_permissions() {
    let mut checked = 0;
    for entry in fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/live")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|ext| ext != "rs") {
            continue;
        }
        let source = fs::read_to_string(&path).unwrap();
        let code = source
            .lines()
            .map(str::trim)
            .filter(|line| !line.starts_with("//"))
            .collect::<String>();
        for flag in [
            "--auto-approve",
            "--auto-accept",
            "--yolo",
            "--dangerously",
            "--allow-dangerously",
            "--bypass",
            "--skip-permissions",
            "--full-auto",
            "--trust-all-tools",
            "--approval-mode",
            "--ask-for-approval",
            "--no-confirm",
            "--unrestricted",
            "\"-y\"",
        ] {
            assert!(!code.contains(flag), "{path:?}: {flag}");
        }
        for mode in code.split("--permission-mode").skip(1) {
            assert!(
                mode.starts_with("\", \"default\"") || mode.starts_with("\",\"default\""),
                "{path:?}"
            );
        }
        if path.ends_with("claude_languages.rs") {
            assert_eq!(code.matches("--permission-mode").count(), 1);
            assert!(code.contains(r#"let allowed = format!("Edit({x})");"#));
            assert!(code.contains(r#"&["--allowedTools", &allowed]"#));
            assert_eq!(code.matches("--allowedTools").count(), 1);
            checked += 1;
        }
        if path.ends_with("antigravity_whole_file_write.rs") {
            assert!(!code.contains("--allowedTools"));
            checked += 1;
        }
    }
    assert_eq!(checked, 2);
}
