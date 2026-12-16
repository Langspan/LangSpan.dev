use crate::wcp::wire::{
    Discovery, Empty, Failure, FixedInteger, Id, Initialize, Notification, Params, Payload,
    Request, Shape, Success, Summary,
};

type Json = serde_json::Value;

impl Shape for serde_json::Number {
    fn schema() -> Json {
        serde_json::json!({"type":"number"})
    }
}

impl<const N: i32> Shape for FixedInteger<N> {
    fn schema() -> Json {
        serde_json::json!({"type":"integer","minimum":N,"maximum":N})
    }
}

impl Shape for Empty {
    fn schema() -> Json {
        serde_json::json!({"type":"object","maxProperties":0})
    }
}

impl Shape for Summary {
    fn schema() -> Json {
        serde_json::json!({"type":"string","minLength":1,"maxLength":Summary::LIMIT})
    }
}

impl Shape for serde_json::Map<String, Json> {
    fn schema() -> Json {
        serde_json::json!({"type":"object"})
    }
}

pub(super) fn tagged(mut object: Json, tag: &str, value: &str) -> Json {
    object["properties"][tag] = serde_json::json!({"const":value});
    object["required"].as_array_mut().unwrap().push(tag.into());
    object
}

fn without(mut object: Json, forbidden: &str) -> Json {
    object["not"] = serde_json::json!({"required":[forbidden]});
    object
}

pub(in crate::wcp) fn schema() -> Json {
    type Number = serde_json::Number;
    let frames = ["request", "notification", "success", "failure"]
        .map(|name| serde_json::json!({"$ref":format!("#/$defs/{name}")}));
    serde_json::json!({
        "$schema":"https://json-schema.org/draft/2020-12/schema",
        "title":"Workspace Coordination Protocol 0.1",
        "oneOf":frames,
        "$defs":{
            "id":Id::<Number>::schema(),
            "discovery":Discovery::schema(),
            "request":Request::<Number, Initialize, Params>::schema(),
            "notification":without(Notification::schema(), "id"),
            "success":without(Success::<Number>::schema(), "error"),
            "failure":without(Failure::<Number>::schema(), "result"),
            "errorData":Payload::<serde_json::Map<String, Json>>::schema(),
        }
    })
}
