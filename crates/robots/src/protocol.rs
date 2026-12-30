//! Stable robot IPC, version 1. One JSON object per line, camelCase fields.

use desk_core::{ApiError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const IPC_VERSION: u32 = 1;
pub const MAX_LINE_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hello {
    pub v: u32,
    #[serde(rename = "type")]
    pub kind: String,
    pub robot_id: String,
    pub account_key: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum IpcMessage {
    #[serde(rename = "hello")]
    Hello {
        v: u32,
        #[serde(rename = "robotId")]
        robot_id: String,
        #[serde(rename = "accountKey")]
        account_key: String,
    },
    #[serde(rename = "ready")]
    Ready { v: u32 },
    #[serde(rename = "call")]
    Call {
        v: u32,
        id: u64,
        method: String,
        #[serde(default)]
        params: Value,
    },
    #[serde(rename = "result")]
    Result {
        v: u32,
        id: u64,
        ok: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        result: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<Value>,
    },
    #[serde(rename = "shutdown")]
    Shutdown { v: u32 },
}

impl IpcMessage {
    pub fn version(&self) -> u32 {
        match self {
            Self::Hello { v, .. }
            | Self::Ready { v }
            | Self::Call { v, .. }
            | Self::Result { v, .. }
            | Self::Shutdown { v } => *v,
        }
    }
}

pub fn encode_line(message: &IpcMessage) -> Result<String, ApiError> {
    let mut line = serde_json::to_string(message)
        .map_err(|_| ApiError::new(ErrorCode::Internal, "Не удалось собрать кадр IPC робота."))?;
    if line.len() > MAX_LINE_BYTES {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "Кадр IPC робота длиннее 64 КиБ.",
        ));
    }
    line.push('\n');
    Ok(line)
}

pub fn decode_line(line: &str) -> Result<IpcMessage, ApiError> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "Пустой кадр IPC робота.",
        ));
    }
    if trimmed.len() > MAX_LINE_BYTES {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "Кадр IPC робота длиннее 64 КиБ.",
        ));
    }
    let message: IpcMessage = serde_json::from_str(trimmed).map_err(|_| {
        ApiError::new(
            ErrorCode::InvalidArgument,
            "Кадр IPC робота не является JSON версии 1.",
        )
    })?;
    if message.version() != IPC_VERSION {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "Версия IPC робота не поддерживается.",
        )
        .with_detail("ipcVersion", &message.version().to_string()));
    }
    Ok(message)
}

pub fn hello(robot_id: &str, account_key: &str) -> IpcMessage {
    IpcMessage::Hello {
        v: IPC_VERSION,
        robot_id: robot_id.to_string(),
        account_key: account_key.to_string(),
    }
}

pub fn ready() -> IpcMessage {
    IpcMessage::Ready { v: IPC_VERSION }
}

pub fn shutdown() -> IpcMessage {
    IpcMessage::Shutdown { v: IPC_VERSION }
}

pub fn call(id: u64, method: &str, params: Value) -> IpcMessage {
    IpcMessage::Call {
        v: IPC_VERSION,
        id,
        method: method.to_string(),
        params,
    }
}

pub fn result_ok(id: u64, result: Value) -> IpcMessage {
    IpcMessage::Result {
        v: IPC_VERSION,
        id,
        ok: true,
        result: Some(result),
        error: None,
    }
}

pub fn result_err(id: u64, error: &ApiError) -> IpcMessage {
    IpcMessage::Result {
        v: IPC_VERSION,
        id,
        ok: false,
        result: None,
        error: serde_json::to_value(error).ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn hello_roundtrip_is_version_1() {
        let line = encode_line(&hello("sidecar", "tinvest-sandbox-default:tinvest:acc-1")).unwrap();
        let decoded = decode_line(&line).unwrap();
        assert_eq!(
            decoded,
            hello("sidecar", "tinvest-sandbox-default:tinvest:acc-1")
        );
        assert!(line.contains("\"accountKey\""));
        assert!(!line.contains("token"));
    }

    #[test]
    fn unknown_version_is_rejected() {
        let err = decode_line(r#"{"v":2,"type":"ready"}"#).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
    }

    #[test]
    fn call_and_result_keep_engine_method_names() {
        let call = call(7, "preview", json!({"ticker": "SBER", "qtyLots": 1}));
        let decoded = decode_line(&encode_line(&call).unwrap()).unwrap();
        assert_eq!(decoded, call);
        let ok = result_ok(7, json!({"dryRun": true}));
        assert_eq!(decode_line(&encode_line(&ok).unwrap()).unwrap(), ok);
    }
}
