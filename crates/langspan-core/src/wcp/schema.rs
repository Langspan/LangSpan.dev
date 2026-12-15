pub(super) trait Shape {
    const REQUIRED: bool = true;
    fn schema() -> serde_json::Value;
    fn field() -> serde_json::Value {
        Self::schema()
    }
}

impl<T: Shape> Shape for Option<T> {
    const REQUIRED: bool = false;
    fn schema() -> serde_json::Value {
        T::field()
    }
}

impl Shape for String {
    fn schema() -> serde_json::Value {
        serde_json::json!({"type":"string"})
    }
}

pub(super) fn object(fields: &[(&str, serde_json::Value, bool)]) -> serde_json::Value {
    let properties: serde_json::Map<_, _> = fields
        .iter()
        .map(|(name, schema, _)| (name.to_string(), schema.clone()))
        .collect();
    let mut object = serde_json::json!({"type":"object","properties":properties});
    let required: Vec<_> = fields
        .iter()
        .filter_map(|(name, _, req)| req.then_some(name))
        .collect();
    if !required.is_empty() {
        object["required"] = serde_json::json!(required);
    }
    object
}
