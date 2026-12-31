//! Command/callback transport. Production uses `TXmlConnector.dll` on Windows.
//! Tests inject [`crate::mock::MockConnector`].

use desk_core::ApiError;

pub trait TransaqTransport: Send {
    fn send_command(&mut self, xml: &str) -> Result<String, ApiError>;
    fn poll_events(&mut self) -> Vec<String>;
}
