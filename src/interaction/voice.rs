use super::InteractionPort;
use crate::domain::{
    ActiveTurnInput, AlertKind, AttentionKind, AttentionRequest, AttentionResponse, Choice,
    Question,
};
use crate::notification::{Notifier, SpeechPlayback, TtsBackend, TtsEngine};
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;
use std::time::{SystemTime, UNIX_EPOCH};

const WINDOWS_RECOGNIZE_ONCE: &str = r#"
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
Add-Type -AssemblyName System.Speech
$recognizer = [System.Speech.Recognition.SpeechRecognitionEngine]::new()
$recognizer.LoadGrammar([System.Speech.Recognition.DictationGrammar]::new())
$recognizer.SetInputToDefaultAudioDevice()
$result = $recognizer.Recognize([TimeSpan]::FromMilliseconds([int]$args[0]))
if ($null -eq $result) { exit 2 }
[Console]::Out.WriteLine($result.Text)
"#;

const WINDOWS_VOICE_DIAGNOSTIC: &str = r#"
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
Add-Type -AssemblyName System.Speech
$installed = [System.Speech.Recognition.SpeechRecognitionEngine]::InstalledRecognizers()
if ($installed.Count -eq 0) { throw 'No Windows speech recognizer is installed.' }
$recognizer = [System.Speech.Recognition.SpeechRecognitionEngine]::new()
$recognizer.LoadGrammar([System.Speech.Recognition.DictationGrammar]::new())
$recognizer.SetInputToDefaultAudioDevice()
[Console]::Out.WriteLine('recognizer=' + $installed[0].Description)
[Console]::Out.WriteLine('microphone=ready')
$recognizer.Dispose()
$speaker = [System.Speech.Synthesis.SpeechSynthesizer]::new()
$voices = $speaker.GetInstalledVoices() | ForEach-Object { $_.VoiceInfo.Name }
[Console]::Out.WriteLine('tts-voices=' + ($voices -join ', '))
$speaker.Dispose()
"#;

trait SpeechRecognizer: Send {
    fn recognize_once(
        &mut self,
        timeout: Duration,
        on_speech: &mut dyn FnMut(),
    ) -> io::Result<Option<String>>;

    fn name(&self) -> &'static str;
}

struct WindowsSpeechRecognizer;

impl SpeechRecognizer for WindowsSpeechRecognizer {
    fn recognize_once(
        &mut self,
        timeout: Duration,
        on_speech: &mut dyn FnMut(),
    ) -> io::Result<Option<String>> {
        let timeout_ms = timeout.as_millis().to_string();
        let output = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                WINDOWS_RECOGNIZE_ONCE,
                &timeout_ms,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .map_err(|error| {
                io::Error::new(
                    error.kind(),
                    format!("could not start Windows speech recognition: {error}"),
                )
            })?;

        if output.status.code() == Some(2) {
            return Ok(None);
        }
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(io::Error::other(format!(
                "Windows speech recognition failed: {}",
                stderr.trim()
            )));
        }

        let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if !text.is_empty() {
            on_speech();
        }
        Ok((!text.is_empty()).then_some(text))
    }

    fn name(&self) -> &'static str {
        "Windows System.Speech"
    }
}

struct WhisperCliRecognizer {
    capture_exe: PathBuf,
    whisper_exe: PathBuf,
    model: PathBuf,
}

impl WhisperCliRecognizer {
    fn discover() -> Option<Self> {
        let runtime = voice_runtime_dir()?;
        let capture_exe = configured_path(
            "VOICE_DEV_CAPTURE_EXE",
            runtime.join("voice-dev-capture.exe"),
        );
        let whisper_exe = configured_path(
            "VOICE_DEV_WHISPER_EXE",
            runtime.join("whisper/whisper-cli.exe"),
        );
        let model = configured_path(
            "VOICE_DEV_WHISPER_MODEL",
            runtime.join("models/ggml-small.en-q5_1.bin"),
        );
        [
            capture_exe.as_path(),
            whisper_exe.as_path(),
            model.as_path(),
        ]
        .iter()
        .all(|path| path.exists())
        .then_some(Self {
            capture_exe,
            whisper_exe,
            model,
        })
    }

    fn missing_runtime_error() -> io::Error {
        io::Error::new(
            io::ErrorKind::NotFound,
            "the local Whisper runtime is not installed; run scripts/setup-wsl-voice.sh",
        )
    }
}

fn voice_runtime_dir() -> Option<PathBuf> {
    if let Some(path) = env::var_os("VOICE_DEV_RUNTIME") {
        return Some(PathBuf::from(path));
    }
    if let Some(path) = installed_wsl_runtime_dir() {
        return Some(path);
    }
    let output = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "[Console]::Out.Write($env:LOCALAPPDATA + '\\voice-dev')",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let windows = String::from_utf8_lossy(&output.stdout);
    let converted = Command::new("wslpath")
        .args(["-u", windows.trim()])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    converted
        .status
        .success()
        .then(|| PathBuf::from(String::from_utf8_lossy(&converted.stdout).trim().to_owned()))
}

fn installed_wsl_runtime_dir() -> Option<PathBuf> {
    fs::read_dir("/mnt/c/Users")
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path().join("AppData/Local/voice-dev"))
        .find(|path| path.is_dir())
}

impl SpeechRecognizer for WhisperCliRecognizer {
    fn recognize_once(
        &mut self,
        timeout: Duration,
        on_speech: &mut dyn FnMut(),
    ) -> io::Result<Option<String>> {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let wav = env::temp_dir().join(format!("voice-dev-{}-{id}.wav", std::process::id()));
        let windows_wav = windows_path(&wav)?;
        let timeout_ms = timeout.as_millis().to_string();
        let mut capture = Command::new(&self.capture_exe)
            .args([
                "--output",
                &windows_wav,
                "--silence-ms",
                "900",
                "--timeout-ms",
                &timeout_ms,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| {
                io::Error::new(
                    error.kind(),
                    format!("could not start microphone capture: {error}"),
                )
            })?;
        if let Some(stdout) = capture.stdout.take() {
            let mut stdout = BufReader::new(stdout);
            let mut line = String::new();
            while stdout.read_line(&mut line)? != 0 {
                if line.trim() == "speech_started" {
                    on_speech();
                }
                line.clear();
            }
        }
        let status = capture.wait()?;
        let mut capture_error = String::new();
        if let Some(mut stderr) = capture.stderr.take() {
            stderr.read_to_string(&mut capture_error)?;
        }
        if status.code() == Some(2) {
            return Ok(None);
        }
        if !status.success() {
            return Err(io::Error::other(format!(
                "microphone capture failed: {}",
                capture_error.trim()
            )));
        }

        let windows_model = windows_path(&self.model)?;
        eprintln!("[transcribing] local Whisper is processing the utterance…");
        let output = Command::new(&self.whisper_exe)
            .current_dir(self.whisper_exe.parent().unwrap_or_else(|| Path::new(".")))
            .args([
                "--model",
                &windows_model,
                "--file",
                &windows_wav,
                "--language",
                "en",
                "--no-timestamps",
                "--no-prints",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output();
        let _ = fs::remove_file(&wav);
        let output = output.map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("could not start whisper.cpp: {error}"),
            )
        })?;
        if !output.status.success() {
            return Err(io::Error::other(format!(
                "whisper.cpp failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }

        let text = String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let ignored = ["[BLANK_AUDIO]", "(silence)", "[Silence]"];
        Ok(
            (!text.is_empty() && !ignored.iter().any(|value| text.eq_ignore_ascii_case(value)))
                .then_some(text),
        )
    }

    fn name(&self) -> &'static str {
        "local whisper.cpp"
    }
}

fn configured_path(variable: &str, fallback: PathBuf) -> PathBuf {
    env::var_os(variable).map(PathBuf::from).unwrap_or(fallback)
}

fn windows_path(path: &Path) -> io::Result<String> {
    let value = path.to_string_lossy();
    if value.starts_with("\\\\") || value.as_bytes().get(1) == Some(&b':') {
        return Ok(value.into_owned());
    }
    let output = Command::new("wslpath")
        .args(["-w", value.as_ref()])
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "could not convert WSL path for Windows: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VoiceEngine {
    Auto,
    Whisper,
    Windows,
}

impl VoiceEngine {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "auto" => Ok(Self::Auto),
            "whisper" => Ok(Self::Whisper),
            "windows" | "system" => Ok(Self::Windows),
            _ => Err(format!(
                "unknown voice engine {value:?}; expected auto, whisper, or windows"
            )),
        }
    }
}

pub struct LocalVoicePort {
    recognizer: Arc<Mutex<Box<dyn SpeechRecognizer>>>,
    active_listener: Option<mpsc::Receiver<io::Result<Option<String>>>>,
    active_turn_listening: bool,
    narration: Option<SpeechPlayback>,
    notifier: Notifier,
    wake_phrase: String,
    dialog_active: bool,
    speak_responses: bool,
}

pub fn run_wsl_voice_doctor() -> io::Result<()> {
    if std::env::var_os("WSL_INTEROP").is_none() {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "WSL interoperability is not available",
        ));
    }

    let output = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            WINDOWS_VOICE_DIAGNOSTIC,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "voice diagnostic failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }

    print!("{}", String::from_utf8_lossy(&output.stdout));
    if WhisperCliRecognizer::discover().is_some() {
        println!("voice-engine=local whisper.cpp (ready)");
    } else {
        println!("voice-engine=Windows System.Speech (fallback)");
    }
    let tts = TtsBackend::select(TtsEngine::Auto, None, "af_maple", 1.0, None)?;
    println!("tts-engine={}", tts.description());
    Notifier::with_tts(true, tts, true).alert(
        AlertKind::Ready,
        "Voice Dev can reach Windows audio and speech services.",
    )?;
    println!("audio=played");
    Ok(())
}

impl LocalVoicePort {
    pub fn wsl(
        wake_phrase: impl Into<String>,
        engine: VoiceEngine,
        speak: bool,
        tts: TtsBackend,
        audible_alerts: bool,
        start_in_dialog: bool,
        speak_responses: bool,
    ) -> io::Result<Self> {
        if std::env::var_os("WSL_INTEROP").is_none() {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "the current voice adapter requires WSL with Windows interop",
            ));
        }
        let recognizer: Box<dyn SpeechRecognizer> = match engine {
            VoiceEngine::Auto => WhisperCliRecognizer::discover()
                .map(|recognizer| Box::new(recognizer) as Box<dyn SpeechRecognizer>)
                .unwrap_or_else(|| Box::new(WindowsSpeechRecognizer)),
            VoiceEngine::Whisper => Box::new(
                WhisperCliRecognizer::discover()
                    .ok_or_else(WhisperCliRecognizer::missing_runtime_error)?,
            ),
            VoiceEngine::Windows => Box::new(WindowsSpeechRecognizer),
        };
        eprintln!("[voice] recognition engine: {}", recognizer.name());
        Ok(Self {
            recognizer: Arc::new(Mutex::new(recognizer)),
            active_listener: None,
            active_turn_listening: false,
            narration: None,
            notifier: Notifier::with_tts(speak, tts, audible_alerts),
            wake_phrase: wake_phrase.into(),
            dialog_active: start_in_dialog,
            speak_responses,
        })
    }

    fn start_active_listener(&mut self) {
        if !self.active_turn_listening || self.active_listener.is_some() {
            return;
        }
        let recognizer = Arc::clone(&self.recognizer);
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let result = recognizer
                .lock()
                .map_err(|_| io::Error::other("speech recognizer lock was poisoned"))
                .and_then(|mut recognizer| {
                    recognizer.recognize_once(Duration::from_secs(5), &mut || {})
                });
            let _ = sender.send(result);
        });
        self.active_listener = Some(receiver);
    }

    fn active_turn_input(&mut self, heard: &str) -> Option<ActiveTurnInput> {
        let action = dialog_action(heard, &self.wake_phrase, self.dialog_active);
        match action {
            DialogAction::Ignore => None,
            DialogAction::Start(instruction) => {
                self.dialog_active = true;
                instruction.map(ActiveTurnInput::Steer)
            }
            DialogAction::Instruction(instruction) => {
                if is_interrupt_turn_phrase(&normalize_phrase(&instruction)) {
                    Some(ActiveTurnInput::Interrupt)
                } else {
                    Some(ActiveTurnInput::Steer(instruction))
                }
            }
            DialogAction::End => {
                self.dialog_active = false;
                None
            }
            DialogAction::Quit => Some(ActiveTurnInput::Interrupt),
        }
    }

    fn hear(&mut self) -> io::Result<String> {
        loop {
            let mut narration = self.narration.take();
            let mut narration_interrupted = false;
            let result = {
                let mut on_speech = || {
                    if let Some(playback) = narration.as_ref() {
                        playback.cancel();
                        narration_interrupted = true;
                    }
                };
                self.recognizer
                    .lock()
                    .map_err(|_| io::Error::other("speech recognizer lock was poisoned"))?
                    .recognize_once(Duration::from_secs(30), &mut on_speech)
            };
            if narration_interrupted {
                eprintln!("[speech] Response narration interrupted.");
            } else {
                self.narration = narration.take();
            }
            let result = result?;
            match result {
                Some(text) => {
                    eprintln!("\n[heard] {text}");
                    return Ok(text);
                }
                None => eprintln!("[listening] No speech detected; still listening…"),
            }
        }
    }

    fn hear_dialog_instruction(&mut self) -> io::Result<Option<String>> {
        loop {
            if self.dialog_active {
                eprintln!("[listening] Dialog active; listening for your next instruction.");
            } else {
                eprintln!("[listening] Say “{}” to start a dialog.", self.wake_phrase);
            }
            let heard = self.hear()?;
            match dialog_action(&heard, &self.wake_phrase, self.dialog_active) {
                DialogAction::Ignore => {}
                DialogAction::Start(instruction) => {
                    self.dialog_active = true;
                    self.notifier
                        .alert_without_speech(AlertKind::Ready, "Dialog started.")?;
                    if let Some(instruction) = instruction {
                        return Ok(Some(instruction));
                    }
                }
                DialogAction::Instruction(instruction) => return Ok(Some(instruction)),
                DialogAction::End => {
                    self.dialog_active = false;
                    self.notifier
                        .alert_without_speech(AlertKind::Ready, "Dialog closed.")?;
                }
                DialogAction::Quit => return Ok(None),
            }
        }
    }

    fn hear_approval_choice(
        &mut self,
        request: &AttentionRequest,
        choices: &[Choice],
    ) -> io::Result<String> {
        loop {
            let heard = self.hear()?;
            let normalized = normalize_phrase(&heard);
            if is_approval_detail_request(&normalized) {
                self.notifier
                    .alert_with_speech(AlertKind::Attention, &approval_description(request))?;
                self.notifier.alert(
                    AlertKind::Attention,
                    "Say approve once, deny, or stop task.",
                )?;
                continue;
            }
            if let Some(choice) = choices.iter().find(|choice| {
                normalized == normalize_phrase(&choice.id)
                    || normalized == normalize_phrase(&choice.label)
                    || (choice.id == "cancel" && normalized == "stop task")
            }) {
                return Ok(choice.id.clone());
            }
            self.notifier.alert(
                AlertKind::Attention,
                "That was not an available decision. Please say the exact choice.",
            )?;
        }
    }

    fn hear_question_answer(&mut self, question: &Question) -> io::Result<String> {
        let heard = self.hear()?;
        let normalized = normalize_phrase(&heard);
        Ok(question
            .choices
            .iter()
            .find(|choice| normalized == normalize_phrase(&choice.label))
            .map(|choice| choice.label.clone())
            .unwrap_or(heard))
    }
}

impl InteractionPort for LocalVoicePort {
    fn read_instruction(&mut self) -> io::Result<Option<String>> {
        Ok(self
            .hear_dialog_instruction()?
            .or_else(|| Some("/quit".into())))
    }

    fn begin_active_turn(&mut self) -> io::Result<()> {
        self.active_turn_listening = true;
        self.start_active_listener();
        eprintln!("[listening] You can steer Codex or say “stop task” while it works.");
        Ok(())
    }

    fn poll_active_turn(&mut self) -> io::Result<Option<ActiveTurnInput>> {
        let Some(receiver) = self.active_listener.as_ref() else {
            self.start_active_listener();
            return Ok(None);
        };
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => Err(io::Error::other(
                "active-turn speech listener stopped unexpectedly",
            )),
        };
        self.active_listener = None;
        self.start_active_listener();
        match result? {
            Some(heard) => {
                eprintln!("\n[heard while working] {heard}");
                Ok(self.active_turn_input(&heard))
            }
            None => Ok(None),
        }
    }

    fn end_active_turn(&mut self) -> io::Result<()> {
        self.active_turn_listening = false;
        self.active_listener = None;
        Ok(())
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
                .alert_without_speech(AlertKind::Completed, summary)?;
            if let Some(narration) = self.narration.take() {
                narration.cancel();
            }
            self.narration = Some(self.notifier.speak_async(response_for_speech(summary)));
            Ok(())
        } else {
            self.notifier.alert(AlertKind::Completed, "Codex finished.")
        }
    }

    fn request_attention(&mut self, request: &AttentionRequest) -> io::Result<AttentionResponse> {
        let mut answers = BTreeMap::new();
        for question in &request.questions {
            self.notifier
                .alert(AlertKind::Attention, &question.prompt)?;
            let answer = self.hear_question_answer(question)?;
            answers.insert(question.id.clone(), vec![answer]);
        }

        let choice = if request.choices.is_empty() {
            None
        } else {
            // Session-wide approval is intentionally withheld from the voice port. The safe
            // vocal-approval phase adds
            // risk classification and authenticated approval before broader grants are possible.
            let voice_choices = choices_for_voice(&request.choices);
            let prompt = match request.kind {
                AttentionKind::CommandApproval | AttentionKind::FileApproval => {
                    "Codex needs approval. Say approve once, deny, stop task, or ask what needs approval."
                }
                AttentionKind::Question => "Say one of the available choices.",
            };
            self.notifier.alert(AlertKind::Attention, prompt)?;
            Some(self.hear_approval_choice(request, &voice_choices)?)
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

enum WakeResult {
    Ignored,
    WakeOnly,
    Instruction(String),
}

#[derive(Debug, PartialEq, Eq)]
enum DialogAction {
    Ignore,
    Start(Option<String>),
    Instruction(String),
    End,
    Quit,
}

fn dialog_action(value: &str, wake_phrase: &str, active: bool) -> DialogAction {
    match extract_wake_instruction(value, wake_phrase) {
        WakeResult::Ignored if active => DialogAction::Instruction(value.trim().to_owned()),
        WakeResult::Ignored => DialogAction::Ignore,
        WakeResult::WakeOnly => DialogAction::Start(None),
        WakeResult::Instruction(instruction) => {
            let normalized = normalize_phrase(&instruction);
            if is_end_dialog_phrase(&normalized) {
                DialogAction::End
            } else if is_start_dialog_phrase(&normalized) {
                DialogAction::Start(None)
            } else if is_quit_phrase(&normalized) {
                DialogAction::Quit
            } else if active {
                DialogAction::Instruction(instruction)
            } else {
                DialogAction::Start(Some(instruction))
            }
        }
    }
}

fn is_start_dialog_phrase(value: &str) -> bool {
    matches!(
        value,
        "start dialog"
            | "start a dialog"
            | "begin dialog"
            | "begin a dialog"
            | "come here"
            | "lets talk"
            | "let us talk"
    )
}

fn is_end_dialog_phrase(value: &str) -> bool {
    matches!(
        value,
        "go away"
            | "stop listening"
            | "end dialog"
            | "end the dialog"
            | "close dialog"
            | "close the dialog"
            | "stand by"
            | "standby"
            | "go to sleep"
    )
}

fn is_quit_phrase(value: &str) -> bool {
    matches!(
        value,
        "quit" | "exit" | "quit voice dev" | "exit voice dev" | "shut down"
    )
}

fn is_interrupt_turn_phrase(value: &str) -> bool {
    matches!(
        value,
        "stop task"
            | "stop the task"
            | "cancel task"
            | "cancel the task"
            | "interrupt"
            | "interrupt task"
            | "stop working"
    )
}

fn is_approval_detail_request(value: &str) -> bool {
    matches!(
        value,
        "details"
            | "read details"
            | "tell me more"
            | "what needs approval"
            | "what needs my approval"
            | "what does it need approval for"
            | "what does codex need"
            | "what is it asking for"
            | "what am i approving"
    )
}

fn approval_description(request: &AttentionRequest) -> String {
    match request.details.as_deref().map(str::trim) {
        Some(details) if !details.is_empty() => format!("{} {details}", request.summary),
        _ => request.summary.clone(),
    }
}

fn response_for_speech(value: &str) -> String {
    const MAX_RESPONSE_CHARS: usize = 2_000;
    let normalized = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.is_empty() {
        return "Codex finished without a text response.".into();
    }
    let mut chars = normalized.chars();
    let shortened = chars.by_ref().take(MAX_RESPONSE_CHARS).collect::<String>();
    if chars.next().is_some() {
        format!("{shortened}… The remainder is available in the terminal.")
    } else {
        shortened
    }
}

fn extract_wake_instruction(value: &str, wake_phrase: &str) -> WakeResult {
    let value = value.trim();
    let normalized_value = normalize_phrase(value);
    let normalized_wake = normalize_phrase(wake_phrase);
    if normalized_value == normalized_wake {
        return WakeResult::WakeOnly;
    }
    let Some(remainder) = normalized_value.strip_prefix(&normalized_wake) else {
        return WakeResult::Ignored;
    };
    if !remainder.starts_with(' ') {
        return WakeResult::Ignored;
    }

    let wake_word_count = wake_phrase.split_whitespace().count();
    let instruction = value
        .split_whitespace()
        .skip(wake_word_count)
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches(|character: char| !character.is_alphanumeric())
        .to_owned();
    if instruction.is_empty() {
        WakeResult::WakeOnly
    } else {
        WakeResult::Instruction(instruction)
    }
}

fn normalize_phrase(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_alphanumeric() || character.is_whitespace() {
                character.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn choices_for_voice(choices: &[Choice]) -> Vec<Choice> {
    choices
        .iter()
        .filter(|choice| choice.id != "approve-session")
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{
        approval_description, choices_for_voice, dialog_action, extract_wake_instruction,
        is_approval_detail_request, is_interrupt_turn_phrase, normalize_phrase,
        response_for_speech, AttentionKind, AttentionRequest, Choice, DialogAction, WakeResult,
    };

    #[test]
    fn extracts_instruction_after_wake_phrase() {
        let result = extract_wake_instruction("Computer, add validation tests.", "computer");
        assert!(matches!(
            result,
            WakeResult::Instruction(value) if value == "add validation tests"
        ));
    }

    #[test]
    fn ignores_speech_without_wake_phrase() {
        let result = extract_wake_instruction("please add tests", "computer");
        assert!(matches!(result, WakeResult::Ignored));
    }

    #[test]
    fn recognizes_wake_phrase_by_itself() {
        let result = extract_wake_instruction("Computer!", "computer");
        assert!(matches!(result, WakeResult::WakeOnly));
    }

    #[test]
    fn normalizes_exact_voice_decisions() {
        assert_eq!(normalize_phrase("Approve once!"), "approve once");
        assert_ne!(normalize_phrase("yes"), "approve once");
    }

    #[test]
    fn withholds_session_wide_approval_from_voice() {
        let choices = vec![
            Choice {
                id: "approve-once".into(),
                label: "Approve once".into(),
                description: None,
            },
            Choice {
                id: "approve-session".into(),
                label: "Approve for session".into(),
                description: None,
            },
        ];

        let voice_choices = choices_for_voice(&choices);
        assert_eq!(voice_choices.len(), 1);
        assert_eq!(voice_choices[0].id, "approve-once");
    }

    #[test]
    fn parses_supported_voice_engines() {
        use super::VoiceEngine;

        assert_eq!(VoiceEngine::parse("auto"), Ok(VoiceEngine::Auto));
        assert_eq!(VoiceEngine::parse("whisper"), Ok(VoiceEngine::Whisper));
        assert_eq!(VoiceEngine::parse("windows"), Ok(VoiceEngine::Windows));
        assert!(VoiceEngine::parse("unknown").is_err());
    }

    #[test]
    fn first_wake_instruction_starts_dialog() {
        assert_eq!(
            dialog_action("Computer, review this repository", "computer", false),
            DialogAction::Start(Some("review this repository".into()))
        );
    }

    #[test]
    fn active_dialog_accepts_follow_up_without_wake_phrase() {
        assert_eq!(
            dialog_action("now add the missing tests", "computer", true),
            DialogAction::Instruction("now add the missing tests".into())
        );
    }

    #[test]
    fn active_turn_interrupt_requires_an_explicit_phrase() {
        assert!(is_interrupt_turn_phrase("stop task"));
        assert!(is_interrupt_turn_phrase("interrupt"));
        assert!(!is_interrupt_turn_phrase("stop listening"));
        assert!(!is_interrupt_turn_phrase("actually use sqlite"));
    }

    #[test]
    fn wake_phrase_can_close_dialog_without_quitting() {
        assert_eq!(
            dialog_action("Computer, go away", "computer", true),
            DialogAction::End
        );
        assert_eq!(
            dialog_action("Computer stop listening", "computer", true),
            DialogAction::End
        );
    }

    #[test]
    fn dialog_control_requires_wake_phrase() {
        assert_eq!(
            dialog_action("go away", "computer", true),
            DialogAction::Instruction("go away".into())
        );
        assert_eq!(
            dialog_action("Computer quit voice dev", "computer", true),
            DialogAction::Quit
        );
    }

    #[test]
    fn recognizes_requests_for_approval_details() {
        assert!(is_approval_detail_request("what needs approval"));
        assert!(is_approval_detail_request("what am i approving"));
        assert!(!is_approval_detail_request("approve once"));
    }

    #[test]
    fn approval_description_includes_optional_reason() {
        let request = AttentionRequest {
            id: "1".into(),
            kind: AttentionKind::CommandApproval,
            summary: "Codex wants to run cargo test.".into(),
            details: Some("It verifies the change.".into()),
            choices: vec![],
            questions: vec![],
        };
        assert_eq!(
            approval_description(&request),
            "Codex wants to run cargo test. It verifies the change."
        );
    }

    #[test]
    fn spoken_response_is_bounded() {
        let spoken = response_for_speech(&"word ".repeat(1_000));
        assert!(spoken.chars().count() < 2_100);
        assert!(spoken.ends_with("The remainder is available in the terminal."));
    }
}
