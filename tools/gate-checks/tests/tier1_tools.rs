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

#[test]
fn tier1_checks_release_smoke_test_sources() {
    let commands = plan(&[]);
    for check in ["fixed-sleeps", "test-budgets"] {
        assert!(
            commands.iter().any(|argv| argv.contains(&check.into())
                && argv.contains(&"tools/release-smoke/tests".into())),
            "{check}"
        );
    }
}
