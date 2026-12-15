#[cfg(test)]
mod schema;

macro_rules! wire_object {
    ($(#[$attr:meta])* $vis:vis struct $name:ident $(<$($param:ident),+>)? $(ref $reference:literal)? {
        $($(#[serde(skip_serializing_if = $skip:literal)])? $field:ident $(as $key:literal)? : $ty:ty),* $(,)?
    }) => {
        $(#[$attr])*
        $vis struct $name $(<$($param),+>)? {
            $($(#[serde(skip_serializing_if = $skip)])? $(#[serde(rename = $key)])? $field: $ty),*
        }

        #[cfg(test)]
        impl $(<$($param: crate::wcp::schema::Shape),+>)? crate::wcp::schema::Shape
            for $name $(<$($param),+>)? {
            $(fn field() -> serde_json::Value { serde_json::json!({"$ref": $reference}) })?
            fn schema() -> serde_json::Value {
                crate::wcp::schema::object(&[$((
                    wire_object!(@key $field $($key)?),
                    <$ty as crate::wcp::schema::Shape>::field(),
                    <$ty as crate::wcp::schema::Shape>::REQUIRED,
                )),*])
            }
        }
    };
    (@key $field:ident $key:literal) => { $key };
    (@key $field:ident) => { stringify!($field) };
}

macro_rules! wire_strings {
    ($(#[$attr:meta])* enum $name:ident { $($variant:ident = $text:literal),+ $(,)? }) => {
        $(#[$attr])*
        enum $name { $(#[serde(rename = $text)] $variant),+ }

        #[cfg(test)]
        impl crate::wcp::schema::Shape for $name {
            fn schema() -> serde_json::Value {
                serde_json::json!({"type":"string","enum":[$($text),+]})
            }
        }
    };
}

mod wire;
pub use wire::{ErrorKind, Frame, Id, failure, success};

#[cfg(test)]
#[test]
fn published_discovery_frame_schema_matches_wire_types() {
    let published: serde_json::Value =
        serde_json::from_str(include_str!("../../../spec/wcp/v0.1/schema.json")).unwrap();
    assert_eq!(published, wire::schema());
}

wire_object! {
    #[derive(serde::Serialize)]
    pub struct Discovery ref "#/$defs/discovery" {
        protocol_version as "protocolVersion": Version,
        capabilities: Capabilities,
    }
}

wire_strings! {
    #[derive(serde::Serialize, serde::Deserialize)]
    enum Version { V01 = "0.1" }
}

wire_strings! {
    #[derive(serde::Serialize)]
    enum Support { Built = "built", Planned = "planned" }
}

wire_object! {
    #[derive(serde::Serialize)]
    struct Capabilities {
        leases: Leases,
        handoffs: Support,
        gates: Support,
        events: Support,
        skills: Support,
        conflicts: Conflicts,
    }
}

wire_object! {
    #[derive(serde::Serialize)]
    struct Leases { file: Support, task: Planned, build: Planned }
}

wire_strings! {
    #[derive(serde::Serialize)]
    enum Planned { Planned = "planned" }
}

wire_object! {
    #[derive(serde::Serialize)]
    struct Conflicts {
        #[serde(skip_serializing_if = "Option::is_none")]
        semantic: Option<Semantic>,
    }
}

wire_object! {
    #[derive(serde::Serialize)]
    struct Semantic { max_hops as "maxHops": wire::FixedInteger<1>, mode: Mode }
}

impl Semantic {
    fn direct_block() -> Self {
        Self {
            max_hops: wire::FixedInteger,
            mode: Mode::Block,
        }
    }
}

wire_strings! {
    #[derive(serde::Serialize)]
    enum Mode { Block = "block" }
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
