use std::process::Command;

type Lane = Vec<(u64, Vec<String>)>;

fn plan(paths: &[&str]) -> Vec<Vec<String>> {
    let output = Command::new(env!("CARGO_BIN_EXE_gate-checks"))
        .args(["tier1", "--plan"])
        .args(paths)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let (_, _, lanes): (u64, u64, Vec<Lane>) = serde_json::from_slice(&output.stdout).unwrap();
    lanes.into_iter().flatten().map(|(_, argv)| argv).collect()
}

#[test]
fn tier1_formats_each_changed_tool_workspace() {
    let tools = ["tools/gate-checks", "tools/release-smoke"];
    for changed in [vec![], vec![tools[0]], vec![tools[1]], tools.to_vec()] {
        let paths: Vec<_> = changed
            .iter()
            .map(|dir| format!("{dir}/README.md"))
            .collect();
        let commands = plan(&paths.iter().map(String::as_str).collect::<Vec<_>>());
        for tool in tools {
            let manifest = format!("{tool}/Cargo.toml");
            let found = commands.iter().any(|argv| {
                argv.starts_with(&["cargo".into(), "fmt".into()])
                    && argv.contains(&"--check".into())
                    && argv
                        .windows(2)
                        .any(|pair| pair == ["--manifest-path", &manifest])
            });
            assert_eq!(found, changed.contains(&tool), "{tool} for {paths:?}");
        }
    }
}

fn git(dir: &std::path::Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}");
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

#[test]
fn tier1_keeps_each_line_of_parallel_steps_whole() {
    let root = std::env::temp_dir().join(format!("ls-tier1-lines-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (repo, policy) = (root.join("repo"), root.join("policy"));
    std::fs::create_dir_all(repo.join("docs")).unwrap();
    std::fs::create_dir_all(policy.join("scripts")).unwrap();
    let chunks = "printf abcdefgh >&2; ".repeat(40);
    let script = format!(
        "for line in $(seq 20); do printf 'WHOLE %s ' \"$1\" >&2; {chunks}printf ' END\\n' >&2; done\n"
    );
    std::fs::write(policy.join("scripts/gate-checks.sh"), script).unwrap();
    git(&repo, &["init", "-q"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "base"]);
    let base = git(&repo, &["rev-parse", "HEAD"]);
    std::fs::write(repo.join("docs/a.md"), "a\n").unwrap();
    git(&repo, &["add", "docs/a.md"]);
    git(&repo, &["commit", "-q", "-m", "docs"]);
    let log = root.join("gate.log");
    let file = std::fs::File::create(&log).unwrap();
    Command::new(env!("CARGO_BIN_EXE_gate-checks"))
        .arg("tier1")
        .current_dir(&repo)
        .env("LANGSPAN_GATE_CHECKS_POLICY", &policy)
        .env("LANGSPAN_GATE_BASE", &base)
        .env_remove("LANGSPAN_GATE_STARTED")
        .stdout(file.try_clone().unwrap())
        .stderr(file)
        .status()
        .unwrap();
    let text = std::fs::read_to_string(&log).unwrap();
    let whole = format!(" {} END", "abcdefgh".repeat(40));
    let broken: Vec<&str> = text
        .lines()
        .filter(|line| line.contains("WHOLE") || line.contains("abcdefgh") || line.contains("END"))
        .filter(|line| {
            !(line.starts_with("WHOLE ")
                && line.ends_with(&whole)
                && line.matches("WHOLE").count() == 1)
        })
        .collect();
    assert!(
        broken.is_empty(),
        "{} broken lines, first: {:?}",
        broken.len(),
        broken.first()
    );
    for step in ["ratchets", "content"] {
        let lines = text
            .lines()
            .filter(|line| line.starts_with(&format!("WHOLE {step} ")))
            .count();
        assert_eq!(lines, 20, "{step}");
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn a_git_that_hangs_in_path_selection_is_stopped_by_the_total_limit_and_named() {
    let dir = std::env::temp_dir().join(format!("tier1-hang-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let config_nobody_writes = dir.join("gitconfig");
    let made = Command::new("mkfifo").arg(&config_nobody_writes).status();
    assert!(made.unwrap().success());
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let two_seconds_left = (now - 57).to_string();
    let output = Command::new(env!("CARGO_BIN_EXE_gate-checks"))
        .arg("tier1")
        .env("GIT_CONFIG_GLOBAL", &config_nobody_writes)
        .env("LANGSPAN_GATE_BASE", "HEAD")
        .env("LANGSPAN_GATE_STARTED", two_seconds_left)
        .output()
        .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{error}");
    assert!(
        error.contains("land-gate: tier1 timed out in path selection"),
        "{error}"
    );
    assert!(error.contains("git diff --no-renames"), "{error}");
}
