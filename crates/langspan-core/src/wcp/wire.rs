use crate::wcp::{Discovery, Version};
use serde::{Deserialize, Serialize};

macro_rules! id_types {
    ($($variant:ident($ty:ty)),+) => {
        #[derive(Serialize, Deserialize)]
        #[serde(untagged)]
        pub enum Id<N> { $($variant($ty)),+, Null }

        #[cfg(test)]
        impl<N: Shape> Shape for Id<N> {
            fn schema() -> serde_json::Value {
                serde_json::json!({"anyOf":[$(<$ty>::schema()),+, {"type":"null"}]})
            }
            fn field() -> serde_json::Value {
                serde_json::json!({"$ref":"#/$defs/id"})
            }
        }
    };
}

id_types!(Text(String), Number(N));

macro_rules! literal {
    ($name:ident, $text:literal) => {
        wire_strings! {
            #[derive(Serialize, Deserialize)]
            #[serde(try_from = "String")]
            enum $name { Value = $text }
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

wire_object! {
    #[derive(Serialize, Deserialize)]
    struct Request<N, M, P> { jsonrpc: Rpc, id: Id<N>, method: M, params: P }
}

wire_object! {
    #[derive(Deserialize)]
    struct Notification { _rpc as "jsonrpc": Rpc, _method as "method": String }
}

wire_object! {
    #[derive(Deserialize)]
    struct Params { version as "protocolVersion": String }
}

pub enum Frame<N> {
    Invalid,
    Notification,
    Request {
        id: Id<N>,
        discovery: Result<(), ErrorKind>,
    },
}

impl<N: serde::de::DeserializeOwned> Frame<N> {
    pub fn notification<'de>(input: impl serde::Deserializer<'de>) -> Self {
        match Notification::deserialize(input) {
            Ok(_) => Self::Notification,
            Err(_) => Self::Invalid,
        }
    }

    pub fn request<'de>(input: impl serde::Deserializer<'de> + Copy, object_params: bool) -> Self {
        if object_params && let Ok(request) = Request::<N, Initialize, Params>::deserialize(input) {
            let version = serde::de::value::StringDeserializer::<serde::de::value::Error>::new(
                request.params.version,
            );
            let discovery = Version::deserialize(version)
                .map(|_| ())
                .map_err(|_| ErrorKind::UnsupportedVersion);
            return Self::Request {
                id: request.id,
                discovery,
            };
        }
        match Request::<N, String, Option<serde::de::IgnoredAny>>::deserialize(input) {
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

wire_strings! {
    #[derive(Serialize)]
    enum Door { TwoWay = "two-way" }
}

#[derive(Serialize)]
struct Summary(&'static str);

impl Summary {
    const LIMIT: usize = 512;
    const fn new(text: &'static str) -> Self {
        assert!(!text.is_empty() && text.len() <= Self::LIMIT);
        Self(text)
    }
}

wire_object! {
    #[derive(Serialize)]
    struct Payload<T> { structured: T, summary: Summary, door: Door }
}

impl<T> Payload<T> {
    fn new(structured: T, summary: Summary) -> Self {
        Self {
            structured,
            summary,
            door: Door::TwoWay,
        }
    }
}

wire_object! {
    #[derive(Serialize)]
    struct Success<N> { jsonrpc: Rpc, id: Id<N>, result: Payload<Discovery> }
}

const SUPPORTED: &str = "The coordinator supports WCP 0.1.";

pub fn success<N: Serialize>(id: Id<N>, discovery: Discovery) -> impl Serialize {
    Success {
        jsonrpc: Rpc::Value,
        id,
        result: Payload::new(discovery, const { Summary::new(SUPPORTED) }),
    }
}

#[derive(Serialize)]
struct Empty {}

wire_object! {
    #[derive(Serialize)]
    struct Supported { version as "protocolVersion": Version }
}

pub(super) struct FixedInteger<const N: i32>;

impl<const N: i32> Serialize for FixedInteger<N> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_i32(N)
    }
}

wire_object! {
    #[derive(Serialize)]
    struct ErrorFields<C, T> { code: C, data: Payload<T> }
}

macro_rules! errors {
    ($tag:literal, $( $kind:ident($code:literal, $message:literal, $summary:expr, $ty:ty, $details:expr) ),+ $(,)?) => {
        pub enum ErrorKind { $( $kind ),+ }

        #[derive(Serialize)]
        #[serde(tag = $tag)]
        enum RpcError {
            $( #[serde(rename = $message)]
            $kind(ErrorFields<FixedInteger<$code>, $ty>) ),+
        }

        impl ErrorKind {
            fn body(self) -> RpcError {
                match self {
                    $( Self::$kind => RpcError::$kind(ErrorFields { code: FixedInteger, data: Payload::new($details, const { Summary::new($summary) }) }) ),+
                }
            }
        }

        #[cfg(test)]
        impl crate::wcp::schema::Shape for RpcError {
            fn schema() -> serde_json::Value {
                serde_json::json!({"oneOf": [$(
                    schemas::tagged(ErrorFields::<FixedInteger<$code>, $ty>::schema(), $tag, $message)
                ),+]})
            }
        }
    };
}

errors! {
    "message",
    Parse(-32700, "PARSE_ERROR", "Expected a JSON request.", Empty, Empty {}),
    InvalidRequest(-32600, "INVALID_REQUEST", "Expected a JSON-RPC 2.0 request.", Empty, Empty {}),
    MethodNotFound(-32601, "METHOD_NOT_FOUND", "Unknown WCP method.", Empty, Empty {}),
    InvalidParams(-32602, "INVALID_PARAMS", "Supply protocolVersion as a string.", Empty, Empty {}),
    Internal(-32603, "INTERNAL_ERROR", "The coordinator did not return a WCP reply.", Empty, Empty {}),
    UnsupportedVersion(-32004, "UNSUPPORTED_VERSION", SUPPORTED, Supported, Supported {version: Version::V01}),
}

wire_object! {
    #[derive(Serialize)]
    struct Failure<N> { jsonrpc: Rpc, id: Id<N>, error: RpcError }
}

pub fn failure<N: Serialize>(id: Id<N>, kind: ErrorKind) -> impl Serialize {
    Failure {
        jsonrpc: Rpc::Value,
        id,
        error: kind.body(),
    }
}

#[cfg(test)]
use crate::wcp::schema::Shape;

#[cfg(test)]
mod schemas;

#[cfg(test)]
pub(super) use schemas::schema;
