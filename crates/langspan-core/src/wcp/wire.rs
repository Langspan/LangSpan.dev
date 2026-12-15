use super::{Discovery, Version};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema), schemars(rename = "id"))]
#[serde(untagged)]
pub enum Id {
    Text(String),
    Number(serde_json::Number),
    Null,
}

macro_rules! literal {
    ($name:ident, $text:literal) => {
        #[derive(Serialize, Deserialize)]
        #[cfg_attr(test, derive(schemars::JsonSchema), schemars(inline))]
        #[serde(try_from = "String")]
        enum $name {
            #[serde(rename = $text)]
            Value,
        }

        impl TryFrom<String> for $name {
            type Error = &'static str;

            fn try_from(value: String) -> Result<Self, Self::Error> {
                (value == $text).then_some(Self::Value).ok_or($text)
            }
        }
    };
}

literal!(Rpc, "2.0");
literal!(Initialize, "wcp/initialize");

#[derive(Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema), schemars(rename = "request"))]
struct Request<M, P> {
    jsonrpc: Rpc,
    id: Id,
    method: M,
    params: P,
}

#[derive(Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema), schemars(rename = "notification", extend("not" = {"required":["id"]})))]
struct Notification {
    #[serde(rename = "jsonrpc")]
    _rpc: Rpc,
    #[serde(rename = "method")]
    _method: String,
}

#[derive(Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema), schemars(inline))]
struct Params {
    #[serde(rename = "protocolVersion")]
    version: String,
}

pub enum Frame {
    Invalid,
    Notification,
    Request {
        id: Id,
        discovery: Result<(), ErrorKind>,
    },
}

impl Frame {
    pub fn parse(value: &Value) -> Self {
        if !value.is_object() {
            return Self::Invalid;
        }
        if value.get("id").is_none() {
            return match Notification::deserialize(value) {
                Ok(_) => Self::Notification,
                Err(_) => Self::Invalid,
            };
        }
        if value.get("params").is_some_and(Value::is_object)
            && let Ok(request) = Request::<Initialize, Params>::deserialize(value)
        {
            let discovery = Version::deserialize(Value::String(request.params.version))
                .map(|_| ())
                .map_err(|_| ErrorKind::UnsupportedVersion);
            return Self::Request {
                id: request.id,
                discovery,
            };
        }
        match Request::<String, Option<serde::de::IgnoredAny>>::deserialize(value) {
            Ok(request) => {
                let kind = match Initialize::try_from(request.method) {
                    Ok(_) => ErrorKind::InvalidParams,
                    Err(_) => ErrorKind::MethodNotFound,
                };
                Self::Request {
                    id: request.id,
                    discovery: Err(kind),
                }
            }
            Err(_) => Self::Invalid,
        }
    }
}

#[derive(Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema), schemars(inline))]
enum Door {
    #[serde(rename = "two-way")]
    TwoWay,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema), schemars(rename = "{T}Payload"))]
struct Payload<T> {
    structured: T,
    #[cfg_attr(test, schemars(length(min = 1, max = 512)))]
    summary: &'static str,
    door: Door,
}

impl<T> Payload<T> {
    fn new(structured: T, summary: &'static str) -> Self {
        Self {
            structured,
            summary,
            door: Door::TwoWay,
        }
    }
}

#[derive(Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema), schemars(rename = "success", extend("not" = {"required":["error"]})))]
struct Success {
    jsonrpc: Rpc,
    id: Id,
    result: Payload<Discovery>,
}

const SUPPORTED: &str = "The coordinator supports WCP 0.1.";

pub fn success(id: Id, discovery: Discovery) -> impl Serialize {
    Success {
        jsonrpc: Rpc::Value,
        id,
        result: Payload::new(discovery, SUPPORTED),
    }
}

#[derive(Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema), schemars(inline))]
#[serde(deny_unknown_fields)]
struct Empty {}

#[derive(Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema), schemars(inline))]
struct Supported {
    #[serde(rename = "protocolVersion")]
    version: Version,
}

struct Code<const N: i32>;

impl<const N: i32> Serialize for Code<N> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_i32(N)
    }
}

#[cfg(test)]
impl<const N: i32> schemars::JsonSchema for Code<N> {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        format!("Code{N}").into()
    }

    fn inline_schema() -> bool {
        true
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({ "const": N })
    }
}

macro_rules! errors {
    ($( $kind:ident($code:literal, $message:literal, $summary:expr, $ty:ty, $details:expr) ),+ $(,)?) => {
        pub enum ErrorKind { $( $kind ),+ }

        #[derive(Serialize)]
        #[cfg_attr(test, derive(schemars::JsonSchema))]
        #[serde(tag = "message")]
        enum RpcError {
            $( #[serde(rename = $message)]
            $kind { code: Code<$code>, data: Payload<$ty> } ),+
        }

        impl ErrorKind {
            fn body(self) -> RpcError {
                match self {
                    $( Self::$kind => RpcError::$kind { code: Code, data: Payload::new($details, $summary) } ),+
                }
            }
        }
    };
}

errors! {
    Parse(-32700, "PARSE_ERROR", "Expected a JSON request.", Empty, Empty {}),
    InvalidRequest(-32600, "INVALID_REQUEST", "Expected a JSON-RPC 2.0 request.", Empty, Empty {}),
    MethodNotFound(-32601, "METHOD_NOT_FOUND", "Unknown WCP method.", Empty, Empty {}),
    InvalidParams(-32602, "INVALID_PARAMS", "Supply protocolVersion as a string.", Empty, Empty {}),
    Internal(-32603, "INTERNAL_ERROR", "The coordinator did not return a WCP reply.", Empty, Empty {}),
    UnsupportedVersion(-32004, "UNSUPPORTED_VERSION", SUPPORTED, Supported, Supported {version: Version::V01}),
}

#[derive(Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema), schemars(rename = "failure", extend("not" = {"required":["result"]})))]
struct Failure {
    jsonrpc: Rpc,
    id: Id,
    error: RpcError,
}

pub fn failure(id: Id, kind: ErrorKind) -> impl Serialize {
    Failure {
        jsonrpc: Rpc::Value,
        id,
        error: kind.body(),
    }
}

#[cfg(test)]
pub(super) fn schema() -> Value {
    use schemars::generate::{Contract, SchemaSettings};
    let mut settings = SchemaSettings::draft2020_12();
    settings.contract = Contract::Serialize;
    let mut generator = settings.into_generator();
    let frames = [
        generator.subschema_for::<Request<Initialize, Params>>(),
        generator.subschema_for::<Notification>(),
        generator.subschema_for::<Success>(),
        generator.subschema_for::<Failure>(),
    ];
    let error_data = <Payload<serde_json::Map<String, Value>> as schemars::JsonSchema>::json_schema(
        &mut generator,
    );
    generator
        .definitions_mut()
        .insert("errorData".into(), error_data.into());
    serde_json::json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "Workspace Coordination Protocol 0.1",
        "oneOf": frames,
        "$defs": generator.definitions(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn request_extensions_and_explicit_null_ids_survive_discovery() {
        for id in [Value::Null, json!(u64::MAX), json!(-2.5), json!("client")] {
            let input = json!({"id":id, "jsonrpc":"2.0", "method":"wcp/initialize", "extra":true,
                "params":{"protocolVersion":"0.1", "extra":[]}
            });
            let Frame::Request {
                id: parsed,
                discovery: Ok(()),
            } = Frame::parse(&input)
            else {
                panic!("expected discovery request for {input}");
            };
            assert_eq!(serde_json::to_value(parsed).unwrap(), id);
        }
    }

    #[test]
    fn malformed_params_do_not_hide_the_method_or_turn_an_id_into_a_notification() {
        let mut input = json!({"jsonrpc":"2.0", "method":"future", "params":["0.1"]});
        assert!(matches!(Frame::parse(&input), Frame::Notification));
        input["id"] = json!(false);
        assert!(matches!(Frame::parse(&input), Frame::Invalid));
        input["id"] = Value::Null;
        assert!(matches!(
            Frame::parse(&input),
            Frame::Request {
                discovery: Err(ErrorKind::MethodNotFound),
                ..
            }
        ));
        input["method"] = json!("wcp/initialize");
        assert!(matches!(
            Frame::parse(&input),
            Frame::Request {
                discovery: Err(ErrorKind::InvalidParams),
                ..
            }
        ));
    }
}
