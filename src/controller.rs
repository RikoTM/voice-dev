use crate::domain::{ActiveTurnInput, AlertKind, HarnessEvent, SessionConfig};
use crate::harness::{Harness, HarnessError};
use crate::interaction::InteractionPort;
use std::fmt;
use std::io;
use std::time::Duration;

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
            self.interaction.begin_active_turn()?;

            loop {
                if let Some(input) = self.interaction.poll_active_turn()? {
                    match input {
                        ActiveTurnInput::Steer(instruction) => {
                            self.harness.steer_turn(&session, &instruction)?;
                            self.interaction
                                .show_status("Your update was added to the active Codex turn.")?;
                        }
                        ActiveTurnInput::Interrupt => {
                            self.harness.interrupt_turn(&session)?;
                            self.interaction
                                .show_status("Stopping the active Codex turn.")?;
                        }
                    }
                }

                let Some(event) = self
                    .harness
                    .next_event_timeout(Duration::from_millis(100))?
                else {
                    continue;
                };
                match event {
                    HarnessEvent::OutputDelta(delta) => self.interaction.show_delta(&delta)?,
                    HarnessEvent::Status(message) => self.interaction.show_status(&message)?,
                    HarnessEvent::AttentionRequired(request) => {
                        self.interaction.end_active_turn()?;
                        let response = self.interaction.request_attention(&request)?;
                        self.harness.respond(response)?;
                        self.interaction.begin_active_turn()?;
                    }
                    HarnessEvent::Completed { summary } => {
                        self.interaction.end_active_turn()?;
                        self.interaction.show_completion(&summary)?;
                        break;
                    }
                    HarnessEvent::Interrupted => {
                        self.interaction.end_active_turn()?;
                        self.interaction
                            .show_status("The active Codex turn was interrupted.")?;
                        break;
                    }
                    HarnessEvent::Failed { message } => {
                        self.interaction.end_active_turn()?;
                        self.interaction.alert(AlertKind::Error, &message)?;
                        break;
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::Controller;
    use crate::domain::{
        ActiveTurnInput, AlertKind, AttentionRequest, AttentionResponse, HarnessEvent, SandboxMode,
        Session, SessionConfig,
    };
    use crate::harness::{Harness, HarnessError};
    use crate::interaction::InteractionPort;
    use std::collections::VecDeque;
    use std::io;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    struct TestHarness {
        calls: Arc<Mutex<Vec<String>>>,
        events: VecDeque<HarnessEvent>,
    }

    impl Harness for TestHarness {
        fn provider(&self) -> &'static str {
            "test"
        }

        fn start_session(&mut self, _config: &SessionConfig) -> Result<Session, HarnessError> {
            Ok(Session {
                id: "thread".into(),
                provider: "test".into(),
            })
        }

        fn start_turn(&mut self, _session: &Session, prompt: &str) -> Result<(), HarnessError> {
            self.calls.lock().unwrap().push(format!("start:{prompt}"));
            Ok(())
        }

        fn steer_turn(&mut self, _session: &Session, prompt: &str) -> Result<(), HarnessError> {
            self.calls.lock().unwrap().push(format!("steer:{prompt}"));
            Ok(())
        }

        fn interrupt_turn(&mut self, _session: &Session) -> Result<(), HarnessError> {
            self.calls.lock().unwrap().push("interrupt".into());
            Ok(())
        }

        fn next_event_timeout(
            &mut self,
            _timeout: Duration,
        ) -> Result<Option<HarnessEvent>, HarnessError> {
            Ok(self.events.pop_front())
        }

        fn respond(&mut self, _response: AttentionResponse) -> Result<(), HarnessError> {
            Ok(())
        }
    }

    struct TestInteraction {
        instructions: VecDeque<String>,
        active_inputs: VecDeque<Option<ActiveTurnInput>>,
    }

    impl InteractionPort for TestInteraction {
        fn read_instruction(&mut self) -> io::Result<Option<String>> {
            Ok(self.instructions.pop_front())
        }

        fn poll_active_turn(&mut self) -> io::Result<Option<ActiveTurnInput>> {
            Ok(self.active_inputs.pop_front().flatten())
        }

        fn show_delta(&mut self, _delta: &str) -> io::Result<()> {
            Ok(())
        }

        fn show_status(&mut self, _message: &str) -> io::Result<()> {
            Ok(())
        }

        fn show_completion(&mut self, _summary: &str) -> io::Result<()> {
            Ok(())
        }

        fn request_attention(
            &mut self,
            _request: &AttentionRequest,
        ) -> io::Result<AttentionResponse> {
            unreachable!("this test does not request attention")
        }

        fn alert(&mut self, _kind: AlertKind, _message: &str) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn steers_and_interrupts_an_active_turn() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let harness = TestHarness {
            calls: Arc::clone(&calls),
            events: VecDeque::from([
                HarnessEvent::Status("working".into()),
                HarnessEvent::Interrupted,
            ]),
        };
        let interaction = TestInteraction {
            instructions: VecDeque::from(["initial task".into(), "/quit".into()]),
            active_inputs: VecDeque::from([
                Some(ActiveTurnInput::Steer("include tests".into())),
                Some(ActiveTurnInput::Interrupt),
            ]),
        };

        Controller::new(harness, interaction)
            .run(SessionConfig {
                cwd: PathBuf::from("."),
                sandbox: SandboxMode::WorkspaceWrite,
            })
            .unwrap();

        assert_eq!(
            *calls.lock().unwrap(),
            ["start:initial task", "steer:include tests", "interrupt"]
        );
    }
}
