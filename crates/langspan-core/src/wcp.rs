#[cfg(test)]
#[test]
fn published_discovery_frame_schema_matches_wire_types() {
    let published: serde_json::Value =
        serde_json::from_str(include_str!("../../../spec/wcp/v0.1/schema.json")).unwrap();
    assert_eq!(published, wire::schema());
}

#[derive(serde::Serialize)]
struct Discovery {
    #[serde(rename = "protocolVersion")]
    protocol_version: Version,
    capabilities: Capabilities,
}

#[derive(serde::Serialize)]
enum Version {
    #[serde(rename = "0.1")]
    V01,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "lowercase")]
enum Support {
    Built,
    Planned,
}

#[derive(serde::Serialize)]
struct Capabilities {
    leases: Leases,
    handoffs: Support,
    gates: Support,
    events: Support,
    skills: Support,
    conflicts: Conflicts,
}

#[derive(serde::Serialize)]
struct Leases {
    file: Support,
    task: Planned,
    build: Planned,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "lowercase")]
enum Planned {
    Planned,
}

#[derive(serde::Serialize)]
struct Conflicts {
    #[serde(skip_serializing_if = "Option::is_none")]
    semantic: Option<Semantic>,
}

#[derive(serde::Serialize)]
struct Semantic {
    #[serde(rename = "maxHops")]
    max_hops: u8,
    mode: Mode,
}

impl Semantic {
    fn direct_block() -> Self {
        Self {
            max_hops: 1,
            mode: Mode::Block,
        }
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "lowercase")]
enum Mode {
    Block,
}

pub fn wcp_discovery(
    tools: &[&str],
    skills: bool,
    semantic_blocking: bool,
) -> impl serde::Serialize {
    let support = |available| {
        if available {
            Support::Built
        } else {
            Support::Planned
        }
    };
    Discovery {
        protocol_version: Version::V01,
        capabilities: Capabilities {
            leases: Leases {
                file: support(
                    tools.contains(&"langspan_admit") && tools.contains(&"langspan_complete"),
                ),
                task: Planned::Planned,
                build: Planned::Planned,
            },
            handoffs: support(tools.contains(&"langspan_handoff")),
            gates: support(tools.contains(&"langspan_integrate_check")),
            events: support(tools.contains(&"langspan_events")),
            skills: support(skills),
            conflicts: Conflicts {
                semantic: semantic_blocking.then(Semantic::direct_block),
            },
        },
    }
}
