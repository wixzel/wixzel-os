//! JSON-RPC 2.0 messages.

use serde_json::{Value, json};

pub const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;
pub const INTERNAL: i64 = -32603;
/// Not allowed by policy, or not available to this caller.
pub const NOT_PERMITTED: i64 = -32001;
/// The provider failed, timed out or returned invalid output.
pub const PROVIDER_FAILED: i64 = -32003;
/// No such thing, or nothing this caller may see: the same either way.
pub const NOT_FOUND: i64 = -32004;

#[derive(Debug, Clone, PartialEq)]
pub struct Error {
    pub code: i64,
    pub message: String,
    pub data: Option<Value>,
}

impl Error {
    pub fn new(code: i64, message: impl Into<String>) -> Error {
        Error {
            code,
            message: message.into(),
            data: None,
        }
    }

    pub fn with_data(code: i64, message: impl Into<String>, data: Value) -> Error {
        Error {
            code,
            message: message.into(),
            data: Some(data),
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.message, self.code)
    }
}

impl std::error::Error for Error {}

pub struct Request {
    pub id: Value,
    pub method: String,
    pub params: Value,
}

impl Request {
    pub fn parse(bytes: &[u8]) -> Result<Request, (Value, Error)> {
        let v: Value = serde_json::from_slice(bytes)
            .map_err(|_| (Value::Null, Error::new(PARSE_ERROR, "not JSON")))?;
        let id = v.get("id").cloned().unwrap_or(Value::Null);
        let invalid = |m: &str| (id.clone(), Error::new(INVALID_REQUEST, m));
        if v.get("jsonrpc") != Some(&json!("2.0")) {
            return Err(invalid("jsonrpc must be \"2.0\""));
        }
        if !(id.is_string() || id.is_number()) {
            return Err(invalid("requests need an id"));
        }
        let method = v
            .get("method")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("method must be a string"))?
            .to_owned();
        let params = v.get("params").cloned().unwrap_or_else(|| json!({}));
        if !params.is_object() {
            return Err(invalid("params must be an object"));
        }
        Ok(Request { id, method, params })
    }
}

pub fn result_reply(id: &Value, result: Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string()
}

pub fn error_reply(id: &Value, e: Error) -> String {
    let mut error = json!({ "code": e.code, "message": e.message });
    if let Some(data) = e.data {
        error["data"] = data;
    }
    json!({ "jsonrpc": "2.0", "id": id, "error": error }).to_string()
}
