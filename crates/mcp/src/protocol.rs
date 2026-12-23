//! JSON-RPC 2.0 / MCP stdio framing and request dispatch.

use desk_core::{ApiError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::tools::{call_tool, tool_definitions, McpContext};

pub const MCP_PROTOCOL_VERSION: &str = "2024-11-05";
pub const SERVER_NAME: &str = "desk-mcp";
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Deserialize)]
pub struct JsonRpcRequest {
    pub jsonrpc: Option<String>,
    #[serde(default)]
    pub id: Option<Value>,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct JsonRpcResponse {
    pub jsonrpc: &'static str,
    pub id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<JsonRpcError>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct JsonRpcError {
    pub code: i32,
    pub message: String,
}

impl JsonRpcResponse {
    pub fn ok(id: Value, result: Value) -> Self {
        Self {
            jsonrpc: "2.0",
            id,
            result: Some(result),
            error: None,
        }
    }

    pub fn err(id: Value, code: i32, message: impl Into<String>) -> Self {
        Self {
            jsonrpc: "2.0",
            id,
            result: None,
            error: Some(JsonRpcError {
                code,
                message: message.into(),
            }),
        }
    }
}

/// Process one JSON-RPC line. Returns `None` for notifications that require no reply.
pub async fn handle_line(line: &str, ctx: &McpContext) -> Option<JsonRpcResponse> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let req: JsonRpcRequest = match serde_json::from_str(trimmed) {
        Ok(req) => req,
        Err(_) => return Some(JsonRpcResponse::err(Value::Null, -32700, "Parse error")),
    };

    // Notifications (no id, or method starting with "notifications/") receive no response.
    let is_notification = req.id.is_none() || req.method.starts_with("notifications/");
    if is_notification {
        return None;
    }
    let id = req.id.unwrap_or(Value::Null);

    match req.method.as_str() {
        "initialize" => Some(JsonRpcResponse::ok(
            id,
            json!({
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": {
                    "tools": {}
                },
                "serverInfo": {
                    "name": SERVER_NAME,
                    "version": SERVER_VERSION
                }
            }),
        )),
        "ping" => Some(JsonRpcResponse::ok(id, json!({}))),
        "tools/list" => Some(JsonRpcResponse::ok(
            id,
            json!({ "tools": tool_definitions() }),
        )),
        "tools/call" => {
            let tool_name = req.params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = req
                .params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));

            if tool_name.is_empty() {
                let err = ApiError::new(
                    ErrorCode::InvalidArgument,
                    "Поле params.name обязательно для tools/call.",
                );
                return Some(JsonRpcResponse::ok(id, mcp_error_result(&err)));
            }

            let result = match call_tool(tool_name, args, ctx).await {
                Ok(payload) => mcp_ok_result(&payload),
                Err(api_err) => mcp_error_result(&api_err),
            };
            Some(JsonRpcResponse::ok(id, result))
        }
        _ => Some(JsonRpcResponse::err(
            id,
            -32601,
            format!("Method not found: {}", req.method),
        )),
    }
}

fn mcp_ok_result(payload: &Value) -> Value {
    let text = serde_json::to_string(payload).unwrap_or_else(|_| "{}".to_string());
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": false
    })
}

fn mcp_error_result(err: &ApiError) -> Value {
    let text = serde_json::to_string(err).unwrap_or_else(|_| {
        "{\"isError\":true,\"code\":\"Internal\",\"message\":\"Serialization error\",\"retryable\":true}".to_string()
    });
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": true
    })
}
