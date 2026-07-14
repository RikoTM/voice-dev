use crate::domain::AlertKind;
use std::io::{self, Write};
use std::process::{Command, Stdio};

pub struct Notifier {
    speak: bool,
}

impl Notifier {
    pub fn new(speak: bool) -> Self {
        Self { speak }
    }

    pub fn alert(&self, kind: AlertKind, message: &str) -> io::Result<()> {
        // The terminal bell is a dependency-free audio alert and remains useful over SSH.
        print!("\x07");
        io::stdout().flush()?;
        eprintln!("\n[{}] {message}", label(kind));
        if self.speak {
            speak(message);
        }
        Ok(())
    }
}

fn label(kind: AlertKind) -> &'static str {
    match kind {
        AlertKind::Ready => "ready",
        AlertKind::Working => "working",
        AlertKind::Completed => "completed",
        AlertKind::Attention => "attention",
        AlertKind::Error => "error",
    }
}

fn speak(message: &str) {
    #[cfg(target_os = "macos")]
    let candidate = ("say", vec![message]);

    #[cfg(target_os = "linux")]
    let candidate = ("spd-say", vec![message]);

    #[cfg(target_os = "windows")]
    let candidate = (
        "powershell",
        vec![
            "-NoProfile",
            "-Command",
            "Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; $s.Speak($args[0])",
            message,
        ],
    );

    let _ = Command::new(candidate.0)
        .args(candidate.1)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}
