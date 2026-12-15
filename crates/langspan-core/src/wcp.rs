use schemars::JsonSchema;
use serde::Serialize;

#[derive(Serialize, JsonSchema)]
pub struct Discovery {
    #[serde(rename = "protocolVersion")]
    pub protocol_version: Version,
    pub capabilities: Capabilities,
}

#[derive(Serialize, JsonSchema)]
pub enum Version {
    #[serde(rename = "0.1")]
    V01,
}

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Support {
    Built,
    Planned,
}

#[derive(Serialize, JsonSchema)]
pub struct Capabilities {
    pub leases: Leases,
    pub handoffs: Support,
    pub gates: Support,
    pub events: Support,
    pub skills: Support,
    pub conflicts: Conflicts,
}

#[derive(Serialize, JsonSchema)]
pub struct Leases {
    pub file: Support,
    pub task: Planned,
    pub build: Planned,
}

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Planned {
    Planned,
}

#[derive(Serialize, JsonSchema)]
pub struct Conflicts {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Semantic")]
    pub semantic: Option<Semantic>,
}

#[derive(Serialize, JsonSchema)]
pub struct Semantic {
    #[serde(rename = "maxHops")]
    #[schemars(range(min = 1, max = 1))]
    max_hops: u8,
    mode: Mode,
}

impl Semantic {
    pub fn direct_block() -> Self {
        Self {
            max_hops: 1,
            mode: Mode::Block,
        }
    }
}

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum Mode {
    Block,
}
