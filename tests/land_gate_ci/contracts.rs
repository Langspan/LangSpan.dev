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
            "crates/langspan-core/tests/event_vectors.rs",
            false,
            true,
            false,
        ),
        (
            "crates/langspan-core/tests/tolerant_responses.rs",
            false,
            true,
            false,
        ),
        ("tests/event_vectors.rs", false, true, false),
        ("tests/tolerant_responses.rs", false, true, false),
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
    let output = std::process::Command::new("python3")
        .args([
            "-I",
            "-B",
            "-c",
            r#"
import os, runpy
gate = runpy.run_path("scripts/land-tier1.py")
os.environ["PATH"] = ""
for lane in gate["plan"](["clients/typescript/README.md"]):
    gate["run_lane"]([step for step in lane if step[1][0] == "node"])
"#,
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Install Node.js"));
}
