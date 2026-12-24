use super::gate_plan;

#[test]
fn tier1_selects_the_contracts_that_read_each_path() {
    let mirror = "rust-source.test.ts";
    let wire = ["tolerant_responses", "event_vectors"];
    let skill = "every_form_of_the_always_loaded_skill_is_at_most_3500_bytes";
    for (path, reads_mirror, reads_wire, renders_skill) in [
        ("docs/usage.md", false, false, false),
        ("crates/langspan-core/src/command.rs", true, true, false),
        ("crates/langspan-core/src/event.rs", true, true, false),
        ("crates/langspan-core/src/swarm.rs", true, true, false),
        ("clients/typescript/src/values.ts", true, false, false),
        (
            "crates/langspan-core/tests/golden/error_codes.txt",
            true,
            false,
            false,
        ),
        ("src/protocol.rs", true, true, false),
        ("src/protocol/subscribe.rs", false, true, false),
        ("fixtures/swarm-ended-event-v10.json", false, true, false),
        (
            "crates/langspan-core/tests/core/event_vectors.rs",
            false,
            true,
            false,
        ),
        (
            "crates/langspan-core/tests/core/tolerant_responses.rs",
            false,
            true,
            false,
        ),
        ("src/skill.md", false, false, true),
        ("src/skill.rs", false, false, true),
        ("src/cli/skill.rs", false, false, true),
        ("src/hosts/vendor.rs", false, false, true),
    ] {
        let commands = gate_plan(&[path])[2].to_string();
        for (check, selected) in [
            (mirror, reads_mirror),
            (wire[0], reads_wire),
            (wire[1], reads_wire),
            (skill, renders_skill),
        ] {
            assert_eq!(commands.contains(check), selected, "{path}: {check}");
        }
    }
}

#[test]
fn selected_mirror_requires_node() {
    let root = super::support::scratch_dir("ls-tier1-node");
    super::shipped_gate(&root, &[], "");
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(root.join("clients/typescript")).unwrap();
    super::support::write_prewarmed_executable(bin.join("gh"), "#!/bin/sh\necho '[]'\n");
    for tool in ["sh", "bash", "git"] {
        let found = std::process::Command::new("/bin/sh")
            .args(["-c", &format!("command -v {tool}")])
            .output()
            .unwrap();
        let at = String::from_utf8(found.stdout).unwrap();
        std::os::unix::fs::symlink(at.trim(), bin.join(tool)).unwrap();
    }
    std::fs::write(root.join("clients/typescript/README.md"), "a\n").unwrap();
    super::support::git(&root, &["init", "-q"]);
    super::support::git(
        &root,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/acme/widgets.git",
        ],
    );
    super::support::git(&root, &["add", "."]);
    super::support::git(&root, &["commit", "-qm", "fixture"]);
    std::fs::write(root.join("clients/typescript/README.md"), "b\n").unwrap();
    super::support::git(&root, &["commit", "-qam", "change the mirror"]);
    let output = super::support::gate_checks_command("tier1")
        .current_dir(&root)
        .env_clear()
        .env("PATH", &bin)
        .env("HOME", &root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("LANGSPAN_GATE_BASE", "HEAD^")
        .env("LANGSPAN_GATE_CHECKS_POLICY", &root)
        .output()
        .unwrap();
    std::fs::remove_dir_all(&root).unwrap();
    assert!(!output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("Install Node.js"),
        "{output:?}"
    );
}
