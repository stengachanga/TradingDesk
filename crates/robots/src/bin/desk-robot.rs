//! Sidecar process. Speaks IPC v1 on stdio. Does not open a broker socket.

use std::io::{BufRead, Write};

use desk_robots::protocol::{call, decode_line, encode_line, ready, IpcMessage, IPC_VERSION};
use serde_json::json;

fn main() {
    if std::env::var("DESK_ROBOT_MODE").ok().as_deref() == Some("crash") {
        std::process::exit(2);
    }

    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    let mut lines = stdin.lock().lines();

    let hello = match lines.next() {
        Some(Ok(line)) => line,
        _ => return,
    };
    let Ok(IpcMessage::Hello { v, .. }) = decode_line(&hello) else {
        return;
    };
    if v != IPC_VERSION {
        return;
    }
    if write_msg(&mut stdout, &ready()).is_err() {
        return;
    }

    // Prove the engine channel before waiting. get_status needs no broker token.
    if write_msg(&mut stdout, &call(1, "get_status", json!({}))).is_err() {
        return;
    }
    if std::env::var("DESK_ROBOT_MODE").ok().as_deref() == Some("crash-after-ready") {
        std::process::exit(3);
    }

    for line in lines {
        let Ok(line) = line else { break };
        match decode_line(&line) {
            Ok(IpcMessage::Shutdown { .. }) => break,
            Ok(IpcMessage::Result { .. }) => {}
            Ok(_) => {}
            Err(_) => break,
        }
    }
}

fn write_msg(stdout: &mut std::io::Stdout, message: &IpcMessage) -> std::io::Result<()> {
    let line = encode_line(message).map_err(|err| std::io::Error::other(err.message))?;
    stdout.write_all(line.as_bytes())?;
    stdout.flush()
}
