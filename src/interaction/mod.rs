mod voice;

pub(crate) use voice::recognize_once;
pub use voice::{run_wsl_voice_doctor, LocalVoicePort, VoiceEngine};

use crate::domain::{ActiveTurnInput, AlertKind, AttentionRequest, AttentionResponse};
use crate::notification::TtsBackend;
use std::collections::BTreeMap;
use std::io::{self, Write};

pub trait InteractionPort {
    fn read_instruction(&mut self) -> io::Result<Option<String>>;
    fn begin_active_turn(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn poll_active_turn(&mut self) -> io::Result<Option<ActiveTurnInput>> {
        Ok(None)
    }
    fn end_active_turn(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn show_delta(&mut self, delta: &str) -> io::Result<()>;
    fn show_status(&mut self, message: &str) -> io::Result<()>;
    fn show_completion(&mut self, summary: &str) -> io::Result<()>;
    fn request_attention(&mut self, request: &AttentionRequest) -> io::Result<AttentionResponse>;
    fn alert(&mut self, kind: AlertKind, message: &str) -> io::Result<()>;
}

pub struct TerminalPort {
    notifier: crate::notification::Notifier,
    speak_responses: bool,
}

impl TerminalPort {
    pub fn new(speak: bool, speak_responses: bool, tts: TtsBackend, audible_alerts: bool) -> Self {
        Self {
            notifier: crate::notification::Notifier::with_tts(speak, tts, audible_alerts),
            speak_responses,
        }
    }

    fn read_line(prompt: &str) -> io::Result<Option<String>> {
        print!("{prompt}");
        io::stdout().flush()?;
        let mut line = String::new();
        if io::stdin().read_line(&mut line)? == 0 {
            return Ok(None);
        }
        Ok(Some(line.trim().to_owned()))
    }
}

impl InteractionPort for TerminalPort {
    fn read_instruction(&mut self) -> io::Result<Option<String>> {
        Self::read_line("\nyou> ")
    }

    fn show_delta(&mut self, delta: &str) -> io::Result<()> {
        print!("{delta}");
        io::stdout().flush()
    }

    fn show_status(&mut self, message: &str) -> io::Result<()> {
        eprintln!("\n[status] {message}");
        Ok(())
    }

    fn show_completion(&mut self, summary: &str) -> io::Result<()> {
        if self.speak_responses {
            self.notifier
                .alert_with_speech(AlertKind::Completed, summary)
        } else {
            self.notifier.alert(AlertKind::Completed, "Codex finished.")
        }
    }

    fn request_attention(&mut self, request: &AttentionRequest) -> io::Result<AttentionResponse> {
        let announcement = if request.choices.is_empty() {
            "Codex needs your input."
        } else {
            "Codex needs approval."
        };
        self.notifier.alert(AlertKind::Attention, announcement)?;
        eprintln!("\n\n[attention] {}", request.summary);
        if let Some(details) = &request.details {
            eprintln!("{details}");
        }

        let mut answers = BTreeMap::new();
        if !request.questions.is_empty() {
            for question in &request.questions {
                eprintln!("\n{}", question.prompt);
                for (index, choice) in question.choices.iter().enumerate() {
                    eprintln!("  {}. {}", index + 1, choice.label);
                }
                let answer = Self::read_line("answer> ")?.unwrap_or_default();
                let selected = answer
                    .parse::<usize>()
                    .ok()
                    .and_then(|index| question.choices.get(index.saturating_sub(1)))
                    .map(|choice| choice.label.clone())
                    .unwrap_or(answer);
                answers.insert(question.id.clone(), vec![selected]);
            }
        }

        let choice = if request.choices.is_empty() {
            None
        } else {
            for (index, choice) in request.choices.iter().enumerate() {
                eprintln!("  {}. {}", index + 1, choice.label);
            }
            let answer = Self::read_line("decision> ")?.unwrap_or_else(|| "deny".into());
            Some(
                answer
                    .parse::<usize>()
                    .ok()
                    .and_then(|index| request.choices.get(index.saturating_sub(1)))
                    .map(|choice| choice.id.clone())
                    .unwrap_or(answer),
            )
        };

        Ok(AttentionResponse {
            request_id: request.id.clone(),
            choice,
            answers,
        })
    }

    fn alert(&mut self, kind: AlertKind, message: &str) -> io::Result<()> {
        self.notifier.alert(kind, message)
    }
}
