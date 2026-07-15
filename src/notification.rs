use crate::domain::AlertKind;
use serde_json::{json, Value};
use std::env;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug)]
pub struct TtsProgram {
    pub path: PathBuf,
    pub args: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TtsEngine {
    #[default]
    Auto,
    Kokoro,
    Windows,
}

impl TtsEngine {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "auto" => Ok(Self::Auto),
            "kokoro" => Ok(Self::Kokoro),
            "windows" | "system" => Ok(Self::Windows),
            _ => Err(format!(
                "unknown TTS engine {value:?}; expected auto, kokoro, or windows"
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum KokoroModel {
    #[default]
    V1_1,
    V1_0,
}

impl KokoroModel {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            "v1_1" | "v1.1" | "1.1" => Ok(Self::V1_1),
            "v1_0" | "v1.0" | "1.0" => Ok(Self::V1_0),
            _ => Err(format!(
                "unknown Kokoro model {value:?}; expected v1_1 or v1_0"
            )),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::V1_1 => "v1_1",
            Self::V1_0 => "v1_0",
        }
    }

    fn directory(self) -> &'static str {
        match self {
            Self::V1_1 => "kokoro-int8-multi-lang-v1_1",
            Self::V1_0 => "kokoro-multi-lang-v1_0",
        }
    }

    fn model_file(self) -> &'static str {
        match self {
            Self::V1_1 => "model.int8.onnx",
            Self::V1_0 => "model.onnx",
        }
    }

    fn default_voice(self) -> &'static str {
        match self {
            Self::V1_1 => "af_maple",
            Self::V1_0 => "af_heart",
        }
    }

    fn max_speaker_id(self) -> i32 {
        match self {
            Self::V1_1 => 102,
            Self::V1_0 => 52,
        }
    }
}

#[derive(Clone)]
pub enum TtsBackend {
    Windows { voice: Option<String> },
    Kokoro(KokoroTts),
    Program(TtsProgram),
}

impl TtsBackend {
    pub fn select(
        engine: TtsEngine,
        windows_voice: Option<String>,
        kokoro_model: KokoroModel,
        kokoro_voice: Option<&str>,
        kokoro_speed: f32,
        program: Option<TtsProgram>,
    ) -> io::Result<Self> {
        if let Some(program) = program {
            return Ok(Self::Program(program));
        }

        match engine {
            TtsEngine::Windows => Ok(Self::Windows {
                voice: windows_voice,
            }),
            TtsEngine::Auto => {
                let sid = kokoro_speaker_id(
                    kokoro_model,
                    kokoro_voice.unwrap_or_else(|| kokoro_model.default_voice()),
                )?;
                Ok(KokoroTts::discover(kokoro_model, sid, kokoro_speed)
                    .map(Self::Kokoro)
                    .unwrap_or(Self::Windows {
                        voice: windows_voice,
                    }))
            }
            TtsEngine::Kokoro => {
                let sid = kokoro_speaker_id(
                    kokoro_model,
                    kokoro_voice.unwrap_or_else(|| kokoro_model.default_voice()),
                )?;
                KokoroTts::discover(kokoro_model, sid, kokoro_speed)
                    .map(Self::Kokoro)
                    .ok_or_else(|| KokoroTts::missing_runtime_error(kokoro_model))
            }
        }
    }

    pub fn description(&self) -> String {
        match self {
            Self::Windows { voice: Some(voice) } => format!("Windows System.Speech ({voice})"),
            Self::Windows { voice: None } => "Windows System.Speech".to_owned(),
            Self::Kokoro(tts) => format!(
                "local Kokoro {} (voice {}, speed {})",
                tts.model.name(),
                kokoro_speaker_name(tts.model, tts.sid),
                tts.speed
            ),
            Self::Program(program) => format!("external program {}", program.path.display()),
        }
    }
}

#[derive(Clone)]
pub struct KokoroTts {
    executable: PathBuf,
    streamer_executable: Option<PathBuf>,
    streamer: Arc<Mutex<Option<KokoroStreamer>>>,
    model_dir: PathBuf,
    model_file: PathBuf,
    model: KokoroModel,
    sid: i32,
    speed: f32,
}

impl KokoroTts {
    fn discover(model: KokoroModel, sid: i32, speed: f32) -> Option<Self> {
        let runtime = voice_runtime_dir()?;
        let executable = configured_path(
            "VOICE_DEV_KOKORO_EXE",
            runtime.join("kokoro/bin/sherpa-onnx-offline-tts.exe"),
        );
        let streamer_executable = configured_path(
            "VOICE_DEV_KOKORO_STREAMER_EXE",
            runtime.join("kokoro/bin/voice-dev-tts.exe"),
        );
        let model_dir = configured_path(
            "VOICE_DEV_KOKORO_MODEL_DIR",
            runtime.join("kokoro").join(model.directory()),
        );
        let model_file = model_dir.join(model.model_file());
        let required = [
            executable.as_path(),
            model_file.as_path(),
            &model_dir.join("voices.bin"),
            &model_dir.join("tokens.txt"),
            &model_dir.join("espeak-ng-data"),
            &model_dir.join("lexicon-us-en.txt"),
            &model_dir.join("lexicon-zh.txt"),
        ];
        required.iter().all(|path| path.exists()).then_some(Self {
            executable,
            streamer_executable: streamer_executable.exists().then_some(streamer_executable),
            streamer: Arc::new(Mutex::new(None)),
            model_dir,
            model_file,
            model,
            sid,
            speed,
        })
    }

    fn missing_runtime_error(model: KokoroModel) -> io::Error {
        let setup = if model == KokoroModel::V1_0 {
            "scripts/setup-kokoro.sh --with-v1-0"
        } else {
            "scripts/setup-kokoro.sh"
        };
        io::Error::new(
            io::ErrorKind::NotFound,
            format!(
                "the local Kokoro {} model is not installed; run {setup}",
                model.name()
            ),
        )
    }

    fn speak(&self, message: &str, cancelled: &AtomicBool) -> io::Result<()> {
        if let Some(executable) = &self.streamer_executable {
            let mut streamer = self
                .streamer
                .lock()
                .map_err(|_| io::Error::other("Kokoro streamer lock was poisoned"))?;
            if streamer.is_none() {
                *streamer = Some(KokoroStreamer::spawn(executable, &self.model_dir)?);
            }
            return streamer
                .as_mut()
                .expect("streamer was initialized")
                .speak(message, self.sid, self.speed, cancelled);
        }

        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let wav = env::temp_dir().join(format!("voice-dev-tts-{}-{id}.wav", std::process::id()));
        let windows_wav = windows_path(&wav)?;
        let model = windows_path(&self.model_file)?;
        let voices = windows_path(&self.model_dir.join("voices.bin"))?;
        let tokens = windows_path(&self.model_dir.join("tokens.txt"))?;
        let data_dir = windows_path(&self.model_dir.join("espeak-ng-data"))?;
        let us_lexicon = windows_path(&self.model_dir.join("lexicon-us-en.txt"))?;
        let zh_lexicon = windows_path(&self.model_dir.join("lexicon-zh.txt"))?;
        let inverse_speed = 1.0 / self.speed;

        let child = Command::new(&self.executable)
            .current_dir(self.executable.parent().unwrap_or_else(|| Path::new(".")))
            .args([
                "--debug=0".to_owned(),
                "--print-args=false".to_owned(),
                format!("--kokoro-model={model}"),
                format!("--kokoro-voices={voices}"),
                format!("--kokoro-tokens={tokens}"),
                format!("--kokoro-data-dir={data_dir}"),
                format!("--kokoro-lexicon={us_lexicon},{zh_lexicon}"),
                format!("--kokoro-length-scale={inverse_speed}"),
                "--num-threads=2".to_owned(),
                format!("--sid={}", self.sid),
                format!("--output-filename={windows_wav}"),
                message.to_owned(),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| {
                io::Error::new(
                    error.kind(),
                    format!("could not start local Kokoro TTS: {error}"),
                )
            })?;
        let outcome = wait_for_child(child, cancelled)?;
        let ChildOutcome::Completed { status, stderr } = outcome else {
            let _ = fs::remove_file(&wav);
            return Ok(());
        };
        if !status.success() {
            let _ = fs::remove_file(&wav);
            return Err(io::Error::other(format!(
                "local Kokoro TTS failed: {}",
                String::from_utf8_lossy(&stderr).trim()
            )));
        }

        let playback = play_windows_wave_cancellable(&windows_wav, cancelled);
        let _ = fs::remove_file(&wav);
        playback
    }
}

struct KokoroStreamer {
    child: Child,
    input: ChildStdin,
    output: Receiver<io::Result<Value>>,
}

impl KokoroStreamer {
    fn spawn(executable: &Path, model_dir: &Path) -> io::Result<Self> {
        let windows_model_dir = windows_path(model_dir)?;
        let mut child = Command::new(executable)
            .current_dir(executable.parent().unwrap_or_else(|| Path::new(".")))
            .args(["--model-dir", &windows_model_dir])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|error| {
                io::Error::new(
                    error.kind(),
                    format!("could not start persistent Kokoro TTS: {error}"),
                )
            })?;
        let input = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("Kokoro streamer stdin was unavailable"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("Kokoro streamer stdout was unavailable"))?;
        let output = spawn_json_reader(stdout);
        let ready = output
            .recv_timeout(Duration::from_secs(90))
            .map_err(|error| {
                io::Error::other(format!("Kokoro streamer did not start: {error}"))
            })??;
        if ready["type"].as_str() != Some("ready") {
            return Err(io::Error::other(format!(
                "Kokoro streamer returned an unexpected startup message: {ready}"
            )));
        }
        Ok(Self {
            child,
            input,
            output,
        })
    }

    fn speak(
        &mut self,
        message: &str,
        sid: i32,
        speed: f32,
        cancelled: &AtomicBool,
    ) -> io::Result<()> {
        self.send(&json!({
            "type": "speak",
            "text": message,
            "sid": sid,
            "speed": speed
        }))?;
        let mut cancellation_sent = false;
        loop {
            if cancelled.load(Ordering::Acquire) && !cancellation_sent {
                self.send(&json!({"type": "cancel"}))?;
                cancellation_sent = true;
            }
            match self.output.recv_timeout(Duration::from_millis(25)) {
                Ok(message) => {
                    let message = message?;
                    if message["type"].as_str() == Some("done") {
                        return Ok(());
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(io::Error::other("Kokoro streamer stopped unexpectedly"));
                }
            }
        }
    }

    fn send(&mut self, message: &Value) -> io::Result<()> {
        serde_json::to_writer(&mut self.input, message)?;
        self.input.write_all(b"\n")?;
        self.input.flush()
    }
}

impl Drop for KokoroStreamer {
    fn drop(&mut self) {
        let _ = self.send(&json!({"type": "quit"}));
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn spawn_json_reader(stdout: ChildStdout) -> Receiver<io::Result<Value>> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut output = BufReader::new(stdout);
        loop {
            let mut line = String::new();
            match output.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {
                    if sender
                        .send(serde_json::from_str(&line).map_err(io::Error::other))
                        .is_err()
                    {
                        break;
                    }
                }
                Err(error) => {
                    let _ = sender.send(Err(error));
                    break;
                }
            }
        }
    });
    receiver
}

#[derive(Clone)]
pub struct Notifier {
    speak: bool,
    tts: TtsBackend,
    audible_alerts: bool,
}

impl Notifier {
    pub fn new(speak: bool) -> Self {
        Self {
            speak,
            tts: TtsBackend::Windows { voice: None },
            audible_alerts: false,
        }
    }

    pub fn with_tts(speak: bool, tts: TtsBackend, audible_alerts: bool) -> Self {
        Self {
            speak,
            tts,
            audible_alerts,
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

    pub fn speak_async(&self, message: String) -> SpeechPlayback {
        let tts = self.tts.clone();
        let cancelled = Arc::new(AtomicBool::new(false));
        let completed = Arc::new(AtomicBool::new(false));
        let worker_cancelled = Arc::clone(&cancelled);
        let worker_completed = Arc::clone(&completed);
        thread::spawn(move || {
            if let Err(error) = speak_cancellable(&message, &tts, &worker_cancelled) {
                eprintln!("[speech error] {error}");
            }
            worker_completed.store(true, Ordering::Release);
        });
        SpeechPlayback {
            cancelled,
            completed,
        }
    }

    fn emit(&self, kind: AlertKind, message: &str, speak_message: bool) -> io::Result<()> {
        eprintln!("\n[{}] {message}", label(kind));
        if self.audible_alerts {
            print!("\x07");
            io::stdout().flush()?;
            play_alert(kind);
        }
        if speak_message {
            speak(message, &self.tts)?;
        }
        Ok(())
    }
}

pub struct SpeechPlayback {
    cancelled: Arc<AtomicBool>,
    completed: Arc<AtomicBool>,
}

impl SpeechPlayback {
    pub fn cancel(&self) -> bool {
        if self.completed.load(Ordering::Acquire) {
            return false;
        }
        self.cancelled.store(true, Ordering::Release);
        true
    }

    pub(crate) fn canceller(&self) -> SpeechCanceller {
        SpeechCanceller {
            cancelled: Arc::clone(&self.cancelled),
            completed: Arc::clone(&self.completed),
        }
    }

    pub fn wait(self) {
        while !self.completed.load(Ordering::Acquire) {
            thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for SpeechPlayback {
    fn drop(&mut self) {
        let _ = self.cancel();
    }
}

pub(crate) struct SpeechCanceller {
    cancelled: Arc<AtomicBool>,
    completed: Arc<AtomicBool>,
}

impl SpeechCanceller {
    pub(crate) fn cancel(&self) -> bool {
        if self.completed.load(Ordering::Acquire) {
            return false;
        }
        self.cancelled.store(true, Ordering::Release);
        true
    }
}

fn play_alert(kind: AlertKind) {
    #[cfg(target_os = "linux")]
    if env::var_os("WSL_INTEROP").is_some() {
        let wave = match kind {
            AlertKind::Ready => r"C:\Windows\Media\chimes.wav",
            AlertKind::Working => r"C:\Windows\Media\Windows Background.wav",
            AlertKind::Completed => r"C:\Windows\Media\notify.wav",
            AlertKind::Attention => r"C:\Windows\Media\Windows Ding.wav",
            AlertKind::Error => r"C:\Windows\Media\Windows Error.wav",
        };
        let _ = play_windows_wave(wave);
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

fn speak(message: &str, tts: &TtsBackend) -> io::Result<()> {
    let cancelled = AtomicBool::new(false);
    speak_cancellable(message, tts, &cancelled)
}

fn speak_cancellable(message: &str, tts: &TtsBackend, cancelled: &AtomicBool) -> io::Result<()> {
    match tts {
        TtsBackend::Program(tts) => speak_program(message, tts, cancelled),
        TtsBackend::Kokoro(tts) => tts.speak(message, cancelled),
        TtsBackend::Windows { voice } => speak_system(message, voice.as_deref(), cancelled),
    }
}

fn speak_program(message: &str, tts: &TtsProgram, cancelled: &AtomicBool) -> io::Result<()> {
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
    let ChildOutcome::Completed { status, stderr } = wait_for_child(child, cancelled)? else {
        return Ok(());
    };
    if !status.success() {
        return Err(io::Error::other(format!(
            "TTS program {} failed: {}",
            tts.path.display(),
            String::from_utf8_lossy(&stderr).trim()
        )));
    }
    Ok(())
}

fn speak_system(message: &str, voice: Option<&str>, cancelled: &AtomicBool) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    if env::var_os("WSL_INTEROP").is_some() {
        const SCRIPT: &str = "$ErrorActionPreference = 'Stop'; Add-Type -AssemblyName System.Speech; $voice = [Console]::In.ReadLine(); $text = [Console]::In.ReadToEnd(); $speaker = New-Object System.Speech.Synthesis.SpeechSynthesizer; if ($voice) { $speaker.SelectVoice($voice) }; $speaker.Speak($text)";
        if let Ok(mut child) = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            if let Some(mut input) = child.stdin.take() {
                let _ = writeln!(input, "{}", voice.unwrap_or_default());
                let _ = input.write_all(message.as_bytes());
            }
            let _ = wait_for_child(child, cancelled);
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

fn play_windows_wave(wave: &str) -> io::Result<()> {
    let cancelled = AtomicBool::new(false);
    play_windows_wave_cancellable(wave, &cancelled)
}

fn play_windows_wave_cancellable(wave: &str, cancelled: &AtomicBool) -> io::Result<()> {
    const SCRIPT: &str = "$ErrorActionPreference = 'Stop'; $path = [Console]::In.ReadToEnd(); $player = New-Object Media.SoundPlayer $path; $player.Load(); $player.PlaySync()";
    let mut child = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut input) = child.stdin.take() {
        input.write_all(wave.as_bytes())?;
    }
    let ChildOutcome::Completed { status, stderr } = wait_for_child(child, cancelled)? else {
        return Ok(());
    };
    if !status.success() {
        return Err(io::Error::other(format!(
            "Windows audio playback failed: {}",
            String::from_utf8_lossy(&stderr).trim()
        )));
    }
    Ok(())
}

enum ChildOutcome {
    Completed { status: ExitStatus, stderr: Vec<u8> },
    Cancelled,
}

fn wait_for_child(mut child: Child, cancelled: &AtomicBool) -> io::Result<ChildOutcome> {
    loop {
        if cancelled.load(Ordering::Acquire) {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(ChildOutcome::Cancelled);
        }
        if let Some(status) = child.try_wait()? {
            let mut stderr = Vec::new();
            if let Some(mut stream) = child.stderr.take() {
                stream.read_to_end(&mut stderr)?;
            }
            return Ok(ChildOutcome::Completed { status, stderr });
        }
        thread::sleep(Duration::from_millis(25));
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

const KOKORO_V1_0_SPEAKERS: [&str; 53] = [
    "af_alloy",
    "af_aoede",
    "af_bella",
    "af_heart",
    "af_jessica",
    "af_kore",
    "af_nicole",
    "af_nova",
    "af_river",
    "af_sarah",
    "af_sky",
    "am_adam",
    "am_echo",
    "am_eric",
    "am_fenrir",
    "am_liam",
    "am_michael",
    "am_onyx",
    "am_puck",
    "am_santa",
    "bf_alice",
    "bf_emma",
    "bf_isabella",
    "bf_lily",
    "bm_daniel",
    "bm_fable",
    "bm_george",
    "bm_lewis",
    "ef_dora",
    "em_alex",
    "ff_siwis",
    "hf_alpha",
    "hf_beta",
    "hm_omega",
    "hm_psi",
    "if_sara",
    "im_nicola",
    "jf_alpha",
    "jf_gongitsune",
    "jf_nezumi",
    "jf_tebukuro",
    "jm_kumo",
    "pf_dora",
    "pm_alex",
    "pm_santa",
    "zf_xiaobei",
    "zf_xiaoni",
    "zf_xiaoxiao",
    "zf_xiaoyi",
    "zm_yunjian",
    "zm_yunxi",
    "zm_yunxia",
    "zm_yunyang",
];

fn kokoro_speaker_id(model: KokoroModel, value: &str) -> io::Result<i32> {
    let normalized = value.trim().to_ascii_lowercase();
    let named = match model {
        KokoroModel::V1_1 => match normalized.as_str() {
            "af_maple" | "maple" => Some(0),
            "af_sol" | "sol" => Some(1),
            "bf_vale" | "vale" => Some(2),
            _ => None,
        },
        KokoroModel::V1_0 => KOKORO_V1_0_SPEAKERS
            .iter()
            .position(|name| *name == normalized)
            .or(match normalized.as_str() {
                "emma" => Some(21),
                "isabella" => Some(22),
                _ => None,
            })
            .map(|sid| sid as i32),
    };
    let sid = match named {
        Some(sid) => sid,
        None => normalized.parse::<i32>().map_err(|_| {
            let expected = match model {
                KokoroModel::V1_1 => "af_maple, af_sol, bf_vale, or speaker ID 0-102",
                KokoroModel::V1_0 => {
                    "a v1_0 speaker name such as bf_emma or bf_isabella, or speaker ID 0-52"
                }
            };
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "unknown Kokoro {} voice {value:?}; expected {expected}",
                    model.name()
                ),
            )
        })?,
    };
    if !(0..=model.max_speaker_id()).contains(&sid) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "Kokoro {} speaker ID must be between 0 and {}",
                model.name(),
                model.max_speaker_id()
            ),
        ));
    }
    Ok(sid)
}

fn kokoro_speaker_name(model: KokoroModel, sid: i32) -> String {
    match model {
        KokoroModel::V1_1 => match sid {
            0 => "af_maple".to_owned(),
            1 => "af_sol".to_owned(),
            2 => "bf_vale".to_owned(),
            _ => sid.to_string(),
        },
        KokoroModel::V1_0 => KOKORO_V1_0_SPEAKERS
            .get(sid as usize)
            .map(|name| (*name).to_owned())
            .unwrap_or_else(|| sid.to_string()),
    }
}

pub fn validate_kokoro_speed(speed: f32) -> Result<f32, String> {
    if speed.is_finite() && (0.5..=2.0).contains(&speed) {
        Ok(speed)
    } else {
        Err("--kokoro-speed must be a number between 0.5 and 2.0".to_owned())
    }
}

#[cfg(all(test, target_family = "unix"))]
mod tests {
    use super::{
        kokoro_speaker_id, kokoro_speaker_name, speak, validate_kokoro_speed, KokoroModel,
        TtsBackend, TtsEngine, TtsProgram,
    };
    use std::fs;
    use std::path::{Path, PathBuf};

    #[test]
    fn external_tts_program_receives_utf8_on_standard_input() {
        let tee = ["/usr/bin/tee", "/bin/tee"]
            .into_iter()
            .find(|candidate| Path::new(candidate).exists())
            .expect("tee is required for this test");
        let output = tempfile::NamedTempFile::new().unwrap();
        let backend = TtsBackend::Program(TtsProgram {
            path: PathBuf::from(tee),
            args: vec![output.path().to_string_lossy().into_owned()],
        });

        speak("A natural voice test.", &backend).unwrap();

        assert_eq!(
            fs::read_to_string(output.path()).unwrap(),
            "A natural voice test."
        );
    }

    #[test]
    fn kokoro_accepts_named_and_numeric_speakers() {
        assert_eq!(kokoro_speaker_id(KokoroModel::V1_1, "af_maple").unwrap(), 0);
        assert_eq!(kokoro_speaker_id(KokoroModel::V1_1, "Sol").unwrap(), 1);
        assert_eq!(kokoro_speaker_id(KokoroModel::V1_1, "102").unwrap(), 102);
        assert!(kokoro_speaker_id(KokoroModel::V1_1, "103").is_err());
        assert!(kokoro_speaker_id(KokoroModel::V1_1, "bf_emma").is_err());

        assert_eq!(kokoro_speaker_id(KokoroModel::V1_0, "bf_emma").unwrap(), 21);
        assert_eq!(
            kokoro_speaker_id(KokoroModel::V1_0, "Isabella").unwrap(),
            22
        );
        assert_eq!(kokoro_speaker_name(KokoroModel::V1_0, 22), "bf_isabella");
        assert!(kokoro_speaker_id(KokoroModel::V1_0, "53").is_err());
        assert!(kokoro_speaker_id(KokoroModel::V1_0, "bf_vale").is_err());
    }

    #[test]
    fn parses_tts_engines_and_validates_kokoro_speed() {
        assert_eq!(TtsEngine::parse("auto").unwrap(), TtsEngine::Auto);
        assert_eq!(TtsEngine::parse("kokoro").unwrap(), TtsEngine::Kokoro);
        assert_eq!(TtsEngine::parse("windows").unwrap(), TtsEngine::Windows);
        assert!(TtsEngine::parse("cloud").is_err());
        assert_eq!(KokoroModel::parse("v1.1").unwrap(), KokoroModel::V1_1);
        assert_eq!(KokoroModel::parse("v1_0").unwrap(), KokoroModel::V1_0);
        assert!(KokoroModel::parse("latest").is_err());
        assert_eq!(validate_kokoro_speed(1.1).unwrap(), 1.1);
        assert!(validate_kokoro_speed(0.49).is_err());
        assert!(validate_kokoro_speed(f32::NAN).is_err());
    }
}
