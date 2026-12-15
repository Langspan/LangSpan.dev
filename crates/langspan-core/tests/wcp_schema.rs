use langspan_core::wcp::Discovery;
use schemars::generate::{Contract, SchemaSettings};
use serde_json::Value;

#[test]
fn discovery_wire_type_matches_published_schema() {
    let mut settings = SchemaSettings::draft2020_12();
    settings.inline_subschemas = true;
    settings.contract = Contract::Serialize;
    let actual = settings.into_generator().subschema_for::<Discovery>();
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../spec/wcp/v0.1/schema.json"
    );
    let schema: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(actual.as_value(), &schema["$defs"]["discovery"]);
}
