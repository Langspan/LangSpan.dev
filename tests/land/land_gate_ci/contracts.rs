use super::gate_plan;

#[test]
fn tier1_selects_the_contracts_that_read_each_path() {
    let wire = ["tolerant_responses", "event_vectors"];
    let skill = "every_form_of_the_always_loaded_skill_is_at_most_3500_bytes";
    for (path, reads_wire, renders_skill) in [
        ("docs/usage.md", false, false),
        ("crates/langspan-core/src/command.rs", true, false),
        ("crates/langspan-core/src/event.rs", true, false),
        ("crates/langspan-core/src/swarm.rs", true, false),
        (
            "crates/langspan-core/tests/golden/error_codes.txt",
            false,
            false,
        ),
        ("src/protocol.rs", true, false),
        ("src/protocol/subscribe.rs", true, false),
        ("fixtures/swarm-ended-event-v10.json", true, false),
        (
            "crates/langspan-core/tests/core/event_vectors.rs",
            true,
            false,
        ),
        (
            "crates/langspan-core/tests/core/tolerant_responses.rs",
            true,
            false,
        ),
        ("src/skill.md", false, true),
        ("src/skill.rs", false, true),
        ("src/cli/skill.rs", false, true),
        ("src/hosts/vendor.rs", false, true),
    ] {
        let commands = gate_plan(&[path])[2].to_string();
        for (check, selected) in [
            (wire[0], reads_wire),
            (wire[1], reads_wire),
            (skill, renders_skill),
        ] {
            assert_eq!(commands.contains(check), selected, "{path}: {check}");
        }
    }
}
