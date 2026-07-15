use crate::domain::AlertKind;
use crate::interaction::{recognize_once, VoiceEngine};
use crate::notification::{
    validate_kokoro_speed, KokoroModel, Notifier, SpeechPlayback, TtsBackend, TtsEngine,
};
use crate::platform::is_wsl;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::env;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

const STATE_FILE: &str = "voice-state.json";

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct VoiceSettings {
    pub enabled: bool,
    pub server_pid: u32,
    pub voice_engine: String,
    pub tts_engine: String,
    pub tts_voice: Option<String>,
    pub kokoro_model: String,
    pub kokoro_voice: Option<String>,
    pub kokoro_speed: f32,
    pub listen_timeout_seconds: u64,
    pub audible_alerts: bool,
    pub speak_responses: bool,
    pub last_spoken_message: Option<String>,
}

impl Default for VoiceSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            server_pid: std::process::id(),
            voice_engine: "auto".into(),
            tts_engine: "auto".into(),
            tts_voice: None,
            kokoro_model: "v1_1".into(),
            kokoro_voice: None,
            kokoro_speed: 1.0,
            listen_timeout_seconds: 30,
            audible_alerts: false,
            speak_responses: true,
            last_spoken_message: None,
        }
    }
}

pub struct VoiceService {
    settings: VoiceSettings,
    notifier: Option<Notifier>,
    tts_description: Option<String>,
    owns_state: bool,
}

impl VoiceService {
    pub fn new() -> Self {
        Self {
            settings: VoiceSettings::default(),
            notifier: None,
            tts_description: None,
            owns_state: true,
        }
    }

    pub fn from_active_state() -> io::Result<Option<Self>> {
        let settings = match fs::read_to_string(state_path()) {
            Ok(contents) => serde_json::from_str::<VoiceSettings>(&contents)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        if !settings.enabled || !process_is_running(settings.server_pid) {
            return Ok(None);
        }
        Ok(Some(Self {
            settings,
            notifier: None,
            tts_description: None,
            owns_state: false,
        }))
    }

    pub fn enable(&mut self, arguments: &Value) -> io::Result<Value> {
        self.apply_configuration(arguments)?;
        self.settings.enabled = true;
        self.settings.server_pid = std::process::id();
        self.rebuild_notifier()?;
        self.persist()?;
        Ok(json!({
            "enabled": true,
            "message": "Conversational voice mode is enabled. Use converse for spoken responses and follow-up input.",
            "settings": self.status_value()
        }))
    }

    pub fn disable(&mut self) -> io::Result<Value> {
        self.settings.enabled = false;
        self.settings.last_spoken_message = None;
        self.persist()?;
        Ok(json!({
            "enabled": false,
            "message": "Conversational voice mode is disabled. Continue in the normal Codex interface."
        }))
    }

    pub fn configure(&mut self, arguments: &Value) -> io::Result<Value> {
        self.apply_configuration(arguments)?;
        self.rebuild_notifier()?;
        self.persist()?;
        Ok(json!({"configured": true, "settings": self.status_value()}))
    }

    pub fn status(&self) -> Value {
        self.status_value()
    }

    pub fn speak_responses_enabled(&self) -> bool {
        self.settings.speak_responses
    }

    pub fn converse(&mut self, arguments: &Value) -> io::Result<Value> {
        let message = required_string(arguments, "message")?;
        let wait_for_response = arguments
            .get("wait_for_response")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let continuous_listening = arguments
            .get("continuous_listening")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let timeout = timeout_from(arguments, self.settings.listen_timeout_seconds)?;

        if !self.settings.enabled {
            self.settings.enabled = true;
            self.settings.server_pid = std::process::id();
        }
        let notifier = self.notifier()?;
        self.settings.last_spoken_message = Some(message.clone());
        self.persist()?;

        let playback = notifier.speak_async(message);
        if !wait_for_response {
            playback.wait();
            return Ok(json!({"status": "spoken"}));
        }

        let mut playback = Some(playback);
        loop {
            let transcript = self.listen(playback.as_ref(), timeout)?;
            playback = None;
            match transcript {
                Some(transcript) if is_end_dialog_phrase(&transcript) => {
                    self.settings.enabled = false;
                    self.settings.last_spoken_message = None;
                    self.persist()?;
                    return Ok(json!({
                        "status": "dialog-ended",
                        "message": "The user ended voice mode. Do not call converse again unless they re-enable it."
                    }));
                }
                Some(transcript) => {
                    return Ok(json!({
                        "status": "heard",
                        "transcript": transcript,
                        "instruction": "Treat transcript as the user's next conversational instruction."
                    }));
                }
                None if continuous_listening => continue,
                None => {
                    return Ok(json!({
                        "status": "no-speech",
                        "instruction": "No speech was detected during the requested single listening window."
                    }));
                }
            }
        }
    }

    pub fn listen_tool(&mut self, arguments: &Value) -> io::Result<Value> {
        let timeout = timeout_from(arguments, self.settings.listen_timeout_seconds)?;
        match self.listen(None, timeout)? {
            Some(transcript) if is_end_dialog_phrase(&transcript) => {
                self.settings.enabled = false;
                self.persist()?;
                Ok(json!({"status": "dialog-ended"}))
            }
            Some(transcript) => Ok(json!({"status": "heard", "transcript": transcript})),
            None => Ok(json!({"status": "no-speech"})),
        }
    }

    pub fn speak_tool(&mut self, arguments: &Value) -> io::Result<Value> {
        let message = required_string(arguments, "message")?;
        let notifier = self.notifier()?;
        self.settings.last_spoken_message = Some(message.clone());
        self.persist()?;
        notifier.speak_async(message).wait();
        Ok(json!({"status": "spoken"}))
    }

    pub fn speak_completion_if_needed(&mut self, message: &str) -> io::Result<()> {
        if message.trim().is_empty()
            || self.settings.last_spoken_message.as_deref() == Some(message.trim())
        {
            return Ok(());
        }
        self.notifier()?
            .speak_async(message.trim().to_owned())
            .wait();
        Ok(())
    }

    pub fn request_approval(&mut self, description: &str) -> io::Result<Option<bool>> {
        let notifier = self.notifier()?;
        notifier.alert(AlertKind::Attention, "Codex needs approval.")?;
        loop {
            let Some(transcript) = self.listen(None, Duration::from_secs(30))? else {
                return Ok(None);
            };
            match normalize(&transcript).as_str() {
                "approve once" | "allow once" => return Ok(Some(true)),
                "deny" | "decline" | "stop task" | "cancel task" => return Ok(Some(false)),
                "details" | "what needs approval" | "what am i approving" => {
                    notifier.alert_with_speech(AlertKind::Attention, description)?;
                }
                _ => notifier.alert_with_speech(
                    AlertKind::Attention,
                    "Say approve once, deny, or ask what needs approval.",
                )?,
            }
        }
    }

    fn listen(
        &mut self,
        playback: Option<&SpeechPlayback>,
        timeout: Duration,
    ) -> io::Result<Option<String>> {
        if !is_wsl() {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "the current voice service requires WSL with Windows interop",
            ));
        }
        let engine = VoiceEngine::parse(&self.settings.voice_engine).map_err(io::Error::other)?;
        let mut on_speech = || {
            if let Some(playback) = playback {
                let _ = playback.cancel();
            }
        };
        recognize_once(engine, timeout, &mut on_speech)
    }

    fn notifier(&mut self) -> io::Result<Notifier> {
        if self.notifier.is_none() {
            self.rebuild_notifier()?;
        }
        Ok(self
            .notifier
            .as_ref()
            .expect("notifier initialized")
            .clone())
    }

    fn rebuild_notifier(&mut self) -> io::Result<()> {
        let tts_engine = TtsEngine::parse(&self.settings.tts_engine).map_err(io::Error::other)?;
        let kokoro_model =
            KokoroModel::parse(&self.settings.kokoro_model).map_err(io::Error::other)?;
        let tts = TtsBackend::select(
            tts_engine,
            self.settings.tts_voice.clone(),
            kokoro_model,
            self.settings.kokoro_voice.as_deref(),
            self.settings.kokoro_speed,
            None,
        )?;
        self.tts_description = Some(tts.description());
        self.notifier = Some(Notifier::with_tts(true, tts, self.settings.audible_alerts));
        Ok(())
    }

    fn apply_configuration(&mut self, arguments: &Value) -> io::Result<()> {
        if let Some(value) = arguments.get("voice_engine").and_then(Value::as_str) {
            VoiceEngine::parse(value).map_err(io::Error::other)?;
            self.settings.voice_engine = value.to_owned();
        }
        if let Some(value) = arguments.get("tts_engine").and_then(Value::as_str) {
            TtsEngine::parse(value).map_err(io::Error::other)?;
            self.settings.tts_engine = value.to_owned();
        }
        if let Some(value) = arguments.get("tts_voice").and_then(Value::as_str) {
            self.settings.tts_voice = nonempty_optional(value);
        }
        if let Some(value) = arguments.get("kokoro_model").and_then(Value::as_str) {
            KokoroModel::parse(value).map_err(io::Error::other)?;
            self.settings.kokoro_model = value.to_owned();
        }
        if let Some(value) = arguments.get("kokoro_voice").and_then(Value::as_str) {
            self.settings.kokoro_voice = nonempty_optional(value);
        }
        if let Some(value) = arguments.get("kokoro_speed").and_then(Value::as_f64) {
            self.settings.kokoro_speed =
                validate_kokoro_speed(value as f32).map_err(io::Error::other)?;
        }
        if let Some(value) = arguments
            .get("listen_timeout_seconds")
            .and_then(Value::as_u64)
        {
            if !(1..=120).contains(&value) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "listen_timeout_seconds must be between 1 and 120",
                ));
            }
            self.settings.listen_timeout_seconds = value;
        }
        if let Some(value) = arguments.get("audible_alerts").and_then(Value::as_bool) {
            self.settings.audible_alerts = value;
        }
        if let Some(value) = arguments.get("speak_responses").and_then(Value::as_bool) {
            self.settings.speak_responses = value;
        }
        self.notifier = None;
        self.tts_description = None;
        Ok(())
    }

    fn status_value(&self) -> Value {
        json!({
            "enabled": self.settings.enabled,
            "voice_engine": self.settings.voice_engine,
            "tts_engine": self.settings.tts_engine,
            "tts_description": self.tts_description,
            "tts_voice": self.settings.tts_voice,
            "kokoro_model": self.settings.kokoro_model,
            "kokoro_voice": self.settings.kokoro_voice,
            "kokoro_speed": self.settings.kokoro_speed,
            "listen_timeout_seconds": self.settings.listen_timeout_seconds,
            "audible_alerts": self.settings.audible_alerts,
            "speak_responses": self.settings.speak_responses,
            "integration": "mcp",
        })
    }

    fn persist(&self) -> io::Result<()> {
        if !self.owns_state {
            return Ok(());
        }
        let path = state_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let contents = serde_json::to_vec_pretty(&self.settings).map_err(io::Error::other)?;
        fs::write(path, contents)
    }
}

impl Default for VoiceService {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for VoiceService {
    fn drop(&mut self) {
        if !self.owns_state {
            return;
        }
        let path = state_path();
        let remove = fs::read_to_string(&path)
            .ok()
            .and_then(|contents| serde_json::from_str::<VoiceSettings>(&contents).ok())
            .is_some_and(|settings| settings.server_pid == std::process::id());
        if remove {
            let _ = fs::remove_file(path);
        }
    }
}

fn timeout_from(arguments: &Value, default: u64) -> io::Result<Duration> {
    let seconds = arguments
        .get("listen_timeout_seconds")
        .and_then(Value::as_u64)
        .unwrap_or(default);
    if !(1..=120).contains(&seconds) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "listen_timeout_seconds must be between 1 and 120",
        ));
    }
    Ok(Duration::from_secs(seconds))
}

fn required_string(arguments: &Value, key: &str) -> io::Result<String> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{key} must be a non-empty string"),
            )
        })
}

fn nonempty_optional(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

fn normalize(value: &str) -> String {
    value
        .trim()
        .trim_matches(|character: char| character.is_ascii_punctuation())
        .to_ascii_lowercase()
}

fn is_end_dialog_phrase(value: &str) -> bool {
    matches!(
        normalize(value).as_str(),
        "go away"
            | "stop listening"
            | "end dialog"
            | "end dialogue"
            | "disable voice"
            | "turn off voice"
    )
}

fn process_is_running(pid: u32) -> bool {
    PathBuf::from(format!("/proc/{pid}")).exists()
}

pub fn state_path() -> PathBuf {
    if let Some(path) = env::var_os("VOICE_DEV_STATE_DIR") {
        return PathBuf::from(path).join(STATE_FILE);
    }
    if let Some(path) = env::var_os("XDG_STATE_HOME") {
        return PathBuf::from(path).join("voice-dev").join(STATE_FILE);
    }
    if let Some(home) = env::var_os("HOME") {
        return PathBuf::from(home)
            .join(".local/state/voice-dev")
            .join(STATE_FILE);
    }
    env::temp_dir().join(format!("voice-dev-{}-{STATE_FILE}", std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::{is_end_dialog_phrase, VoiceService};
    use serde_json::json;

    #[test]
    fn validates_configuration_without_starting_audio() {
        let mut service = VoiceService::new();
        service
            .apply_configuration(&json!({
                "voice_engine": "whisper",
                "kokoro_model": "v1_0",
                "kokoro_voice": "bf_emma",
                "listen_timeout_seconds": 45
            }))
            .unwrap();
        let status = service.status();
        assert_eq!(status["voice_engine"], "whisper");
        assert_eq!(status["kokoro_model"], "v1_0");
        assert_eq!(status["kokoro_voice"], "bf_emma");
        assert_eq!(status["listen_timeout_seconds"], 45);
    }

    #[test]
    fn recognizes_explicit_dialog_end_phrases_only() {
        assert!(is_end_dialog_phrase("go away"));
        assert!(is_end_dialog_phrase("Turn off voice."));
        assert!(!is_end_dialog_phrase("go away and then review the tests"));
    }
}
