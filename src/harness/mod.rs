pub mod codex;

use crate::domain::{AttentionResponse, HarnessEvent, Session, SessionConfig};
use std::error::Error;
use std::fmt;
use std::time::Duration;

#[derive(Debug)]
pub struct HarnessError(pub String);

impl fmt::Display for HarnessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Error for HarnessError {}

impl From<std::io::Error> for HarnessError {
    fn from(value: std::io::Error) -> Self {
        Self(value.to_string())
    }
}

impl From<serde_json::Error> for HarnessError {
    fn from(value: serde_json::Error) -> Self {
        Self(value.to_string())
    }
}

pub trait Harness {
    fn provider(&self) -> &'static str;
    fn start_session(&mut self, config: &SessionConfig) -> Result<Session, HarnessError>;
    fn start_turn(&mut self, session: &Session, prompt: &str) -> Result<(), HarnessError>;
    fn steer_turn(&mut self, session: &Session, prompt: &str) -> Result<(), HarnessError>;
    fn interrupt_turn(&mut self, session: &Session) -> Result<(), HarnessError>;
    fn next_event_timeout(
        &mut self,
        timeout: Duration,
    ) -> Result<Option<HarnessEvent>, HarnessError>;
    fn respond(&mut self, response: AttentionResponse) -> Result<(), HarnessError>;
}
