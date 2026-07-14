use crate::domain::AlertKind;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

#[derive(Clone, Debug)]
pub struct TtsProgram {
    pub path: PathBuf,
    pub args: Vec<String>,
}

pub struct Notifier {
    speak: bool,
    voice: Option<String>,
    tts_program: Option<TtsProgram>,
}

impl Notifier {
    pub fn new(speak: bool) -> Self {
        Self {
            speak,
            voice: None,
            tts_program: None,
        }
    }

    pub fn with_tts(speak: bool, voice: Option<String>, tts_program: Option<TtsProgram>) -> Self {
        Self {
            speak,
            voice,
            tts_program,
        }
    }

    pub fn alert(&self, kind: AlertKind, message: &str) -> io::Result<()> {
        self.emit(kind, message, self.speak)
    }

    pub fn alert_without_speech(&self, kind: AlertKind, message: &str) -> io::Result<()> {
        self.emit(kind, message, false)
    }

    pub fn alert_with_speech(&self, kind: AlertKind, message: &str) -> io::Result<()> {
        self.emit(kind, message, true)
    }

    fn emit(&self, kind: AlertKind, message: &str, speak_message: bool) -> io::Result<()> {
        // The terminal bell is a dependency-free audio alert and remains useful over SSH.
        print!("\x07");
        io::stdout().flush()?;
        eprintln!("\n[{}] {message}", label(kind));
        play_alert(kind);
        if speak_message {
            speak(message, self.voice.as_deref(), self.tts_program.as_ref())?;
        }
        Ok(())
    }
}

fn play_alert(kind: AlertKind) {
    #[cfg(target_os = "linux")]
    if std::env::var_os("WSL_INTEROP").is_some() {
        let wave = match kind {
            AlertKind::Ready => r"C:\Windows\Media\chimes.wav",
            AlertKind::Working => r"C:\Windows\Media\Windows Background.wav",
            AlertKind::Completed => r"C:\Windows\Media\notify.wav",
            AlertKind::Attention => r"C:\Windows\Media\Windows Ding.wav",
            AlertKind::Error => r"C:\Windows\Media\Windows Error.wav",
        };
        let script = format!(
            "(New-Object Media.SoundPlayer '{}').PlaySync()",
            wave.replace('`', "``").replace('\'', "''")
        );
        let _ = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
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

fn speak(message: &str, voice: Option<&str>, tts_program: Option<&TtsProgram>) -> io::Result<()> {
    if let Some(tts) = tts_program {
        let mut child = Command::new(&tts.path)
            .args(&tts.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| {
                io::Error::new(
                    error.kind(),
                    format!(
                        "could not start TTS program {}: {error}",
                        tts.path.display()
                    ),
                )
            })?;
        if let Some(mut input) = child.stdin.take() {
            input.write_all(message.as_bytes())?;
        }
        let output = child.wait_with_output()?;
        if !output.status.success() {
            return Err(io::Error::other(format!(
                "TTS program {} failed: {}",
                tts.path.display(),
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        return Ok(());
    }

    #[cfg(target_os = "linux")]
    if std::env::var_os("WSL_INTEROP").is_some() {
        const SCRIPT: &str = "Add-Type -AssemblyName System.Speech; $text = [Console]::In.ReadToEnd(); $speaker = New-Object System.Speech.Synthesis.SpeechSynthesizer; if ($env:VOICE_DEV_TTS_VOICE) { $speaker.SelectVoice($env:VOICE_DEV_TTS_VOICE) }; $speaker.Speak($text)";
        if let Ok(mut child) = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
            .env("VOICE_DEV_TTS_VOICE", voice.unwrap_or_default())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            if let Some(mut input) = child.stdin.take() {
                let _ = input.write_all(message.as_bytes());
            }
            // Continuous dialog reopens the microphone as soon as an alert returns. Waiting here
            // prevents the synthesizer from being mistaken for the next user instruction.
            let _ = child.wait();
        }
        return Ok(());
    }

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
    Ok(())
}

#[cfg(all(test, target_family = "unix"))]
mod tests {
    use super::{speak, TtsProgram};
    use std::fs;
    use std::path::{Path, PathBuf};

    #[test]
    fn external_tts_program_receives_utf8_on_standard_input() {
        let tee = ["/usr/bin/tee", "/bin/tee"]
            .into_iter()
            .find(|candidate| Path::new(candidate).exists())
            .expect("tee is required for this test");
        let output = tempfile::NamedTempFile::new().unwrap();
        let program = TtsProgram {
            path: PathBuf::from(tee),
            args: vec![output.path().to_string_lossy().into_owned()],
        };

        speak("A natural voice test.", None, Some(&program)).unwrap();

        assert_eq!(
            fs::read_to_string(output.path()).unwrap(),
            "A natural voice test."
        );
    }
}
