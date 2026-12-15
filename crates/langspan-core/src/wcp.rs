mod wire;
pub use wire::{ErrorKind, Frame, Id, failure, success};

#[cfg(test)]
#[test]
fn published_discovery_frame_schema_matches_wire_types() {
    let published: serde_json::Value =
        serde_json::from_str(include_str!("../../../spec/wcp/v0.1/schema.json")).unwrap();
    assert_eq!(published, wire::schema());
}

#[derive(serde::Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema), schemars(rename = "discovery"))]
pub struct Discovery {
    #[serde(rename = "protocolVersion")]
    protocol_version: Version,
    capabilities: Capabilities,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema), schemars(inline))]
enum Version {
    #[serde(rename = "0.1")]
    V01,
}

#[derive(serde::Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema), schemars(inline))]
#[serde(rename_all = "lowercase")]
enum Support {
    Built,
    Planned,
}

#[derive(serde::Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema), schemars(inline))]
struct Capabilities {
    leases: Leases,
    handoffs: Support,
    gates: Support,
    events: Support,
    skills: Support,
    conflicts: Conflicts,
}

#[derive(serde::Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema), schemars(inline))]
struct Leases {
    file: Support,
    task: Planned,
    build: Planned,
}

#[derive(serde::Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema), schemars(inline))]
#[serde(rename_all = "lowercase")]
enum Planned {
    Planned,
}

#[derive(serde::Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema), schemars(inline))]
struct Conflicts {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, schemars(with = "Semantic"))]
    semantic: Option<Semantic>,
}

#[derive(serde::Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema), schemars(inline))]
struct Semantic {
    #[serde(rename = "maxHops")]
    #[cfg_attr(test, schemars(range(min = 1, max = 1), transform = strip_format))]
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
#[cfg_attr(test, derive(schemars::JsonSchema), schemars(inline))]
#[serde(rename_all = "lowercase")]
enum Mode {
    Block,
}

pub fn wcp_discovery(tools: &[&str], skills: bool, semantic_blocking: bool) -> Discovery {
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

#[cfg(test)]
fn strip_format(schema: &mut schemars::Schema) {
    schema.remove("format");
}
