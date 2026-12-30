//! Isolated robot runtime (P4-1).
//!
//! A robot is a separate process. It talks to the terminal over newline JSON
//! on stdin/stdout. The sidecar binary does not link broker adapters and is
//! started with broker tokens removed from its environment.

pub mod host;
pub mod protocol;

pub use host::{
    normalize_venue, resolve_robot_bin, AllowedTicker, EngineBridge, EngineFuture, RobotHost,
    RobotLimits, RobotSession, BUILTIN_ROBOT_ID,
};
pub use protocol::{decode_line, encode_line, Hello, IpcMessage, IPC_VERSION, MAX_LINE_BYTES};
