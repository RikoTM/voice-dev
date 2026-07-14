use crate::domain::{AlertKind, HarnessEvent, SessionConfig};
use crate::harness::{Harness, HarnessError};
use crate::interaction::InteractionPort;
use std::fmt;
use std::io;

#[derive(Debug)]
pub enum ControllerError {
    Harness(HarnessError),
    Interaction(io::Error),
}

impl fmt::Display for ControllerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Harness(error) => write!(f, "harness error: {error}"),
            Self::Interaction(error) => write!(f, "interaction error: {error}"),
        }
    }
}

impl std::error::Error for ControllerError {}

impl From<HarnessError> for ControllerError {
    fn from(value: HarnessError) -> Self {
        Self::Harness(value)
    }
}

impl From<io::Error> for ControllerError {
    fn from(value: io::Error) -> Self {
        Self::Interaction(value)
    }
}

pub struct Controller<H, I> {
    harness: H,
    interaction: I,
}

impl<H: Harness, I: InteractionPort> Controller<H, I> {
    pub fn new(harness: H, interaction: I) -> Self {
        Self {
            harness,
            interaction,
        }
    }

    pub fn run(&mut self, config: SessionConfig) -> Result<(), ControllerError> {
        let session = self.harness.start_session(&config)?;
        self.interaction.alert(
            AlertKind::Ready,
            &format!("{} session is ready", self.harness.provider()),
        )?;

        while let Some(instruction) = self.interaction.read_instruction()? {
            if instruction.is_empty() {
                continue;
            }
            if matches!(instruction.as_str(), "/quit" | "/exit") {
                break;
            }

            self.harness.start_turn(&session, &instruction)?;
            self.interaction
                .alert(AlertKind::Working, "Codex is working")?;

            loop {
                match self.harness.next_event()? {
                    HarnessEvent::OutputDelta(delta) => self.interaction.show_delta(&delta)?,
                    HarnessEvent::Status(message) => self.interaction.show_status(&message)?,
                    HarnessEvent::AttentionRequired(request) => {
                        let response = self.interaction.request_attention(&request)?;
                        self.harness.respond(response)?;
                    }
                    HarnessEvent::Completed { summary } => {
                        self.interaction.show_completion(&summary)?;
                        break;
                    }
                    HarnessEvent::Failed { message } => {
                        self.interaction.alert(AlertKind::Error, &message)?;
                        break;
                    }
                }
            }
        }
        Ok(())
    }
}
