use std::env;
use std::path::PathBuf;
use std::process::ExitCode;
use voice_dev::controller::Controller;
use voice_dev::domain::{SandboxMode, SessionConfig};
use voice_dev::harness::codex::CodexHarness;
use voice_dev::interaction::{run_wsl_voice_doctor, LocalVoicePort, TerminalPort, VoiceEngine};
use voice_dev::notification::{
    validate_kokoro_speed, KokoroModel, TtsBackend, TtsEngine, TtsProgram,
};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("voice-dev: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let raw_args = env::args().skip(1).collect::<Vec<_>>();
    if raw_args.first().is_some_and(|argument| argument == "mcp") {
        if raw_args.len() != 1 {
            return Err("voice-dev mcp does not accept additional arguments".into());
        }
        voice_dev::mcp::run_stdio()?;
        return Ok(());
    }
    if raw_args
        .first()
        .is_some_and(|argument| argument == "codex-hook")
    {
        let hook = raw_args.get(1).ok_or("codex-hook requires a hook name")?;
        if raw_args.len() != 2 {
            return Err("codex-hook accepts exactly one hook name".into());
        }
        voice_dev::integrations::codex::run_hook(hook)?;
        return Ok(());
    }

    let mut cwd = env::current_dir()?;
    let mut speak = false;
    let mut voice = false;
    let mut wake_phrase = "computer".to_owned();
    let mut voice_engine = VoiceEngine::Auto;
    let mut voice_speech = true;
    let mut tts_voice = None;
    let mut tts_engine = TtsEngine::Auto;
    let mut kokoro_model = KokoroModel::V1_1;
    let mut kokoro_voice = None;
    let mut kokoro_speed = 1.0;
    let mut tts_program = None;
    let mut tts_args = Vec::new();
    let mut audible_alerts = false;
    let mut speak_responses = None;
    let mut start_in_dialog = false;
    let mut voice_doctor = false;
    let mut sandbox = SandboxMode::WorkspaceWrite;
    let mut args = raw_args.into_iter();

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--cwd" => {
                cwd = PathBuf::from(args.next().ok_or("--cwd requires a path")?);
            }
            "--speak" => speak = true,
            "--voice" => voice = true,
            "--voice-engine" => {
                voice_engine =
                    VoiceEngine::parse(&args.next().ok_or("--voice-engine requires a name")?)?;
            }
            "--no-speech" => {
                voice_speech = false;
                speak_responses = Some(false);
            }
            "--speak-responses" => speak_responses = Some(true),
            "--no-speak-responses" => speak_responses = Some(false),
            "--start-in-dialog" => start_in_dialog = true,
            "--tts-voice" => {
                tts_voice = Some(args.next().ok_or("--tts-voice requires a name")?);
            }
            "--tts-engine" => {
                tts_engine = TtsEngine::parse(&args.next().ok_or("--tts-engine requires a name")?)?;
            }
            "--kokoro-voice" => {
                kokoro_voice = Some(args.next().ok_or("--kokoro-voice requires a name or ID")?);
            }
            "--kokoro-model" => {
                kokoro_model = KokoroModel::parse(
                    &args.next().ok_or("--kokoro-model requires v1_1 or v1_0")?,
                )?;
            }
            "--kokoro-speed" => {
                let value = args.next().ok_or("--kokoro-speed requires a number")?;
                kokoro_speed = validate_kokoro_speed(
                    value
                        .parse()
                        .map_err(|_| "--kokoro-speed must be a number between 0.5 and 2.0")?,
                )?;
            }
            "--tts-program" => {
                tts_program = Some(PathBuf::from(
                    args.next().ok_or("--tts-program requires a path")?,
                ));
            }
            "--tts-arg" => tts_args.push(args.next().ok_or("--tts-arg requires a value")?),
            "--audible-alerts" => audible_alerts = true,
            "--voice-doctor" => voice_doctor = true,
            "--wake-phrase" => {
                wake_phrase = args.next().ok_or("--wake-phrase requires a phrase")?;
            }
            "--read-only" => sandbox = SandboxMode::ReadOnly,
            "--help" | "-h" => {
                print_help();
                return Ok(());
            }
            unknown => return Err(format!("unknown argument: {unknown}").into()),
        }
    }

    if tts_program.is_none() && !tts_args.is_empty() {
        return Err("--tts-arg requires --tts-program".into());
    }
    let tts_program = tts_program.map(|path| TtsProgram {
        path,
        args: tts_args,
    });
    if voice_doctor {
        let tts = TtsBackend::select(
            tts_engine,
            tts_voice,
            kokoro_model,
            kokoro_voice.as_deref(),
            kokoro_speed,
            tts_program,
        )?;
        run_wsl_voice_doctor(tts)?;
        return Ok(());
    }

    let speak_responses = speak_responses.unwrap_or(voice || speak);
    let speech_requested = speak || speak_responses || (voice && voice_speech);
    let tts = if speech_requested {
        TtsBackend::select(
            tts_engine,
            tts_voice,
            kokoro_model,
            kokoro_voice.as_deref(),
            kokoro_speed,
            tts_program,
        )?
    } else {
        TtsBackend::Windows { voice: tts_voice }
    };
    if speech_requested {
        eprintln!("[tts] engine: {}", tts.description());
    }

    let config = SessionConfig { cwd, sandbox };
    if voice {
        let harness = CodexHarness::spawn()?;
        let interaction = LocalVoicePort::wsl(
            wake_phrase,
            voice_engine,
            voice_speech,
            tts,
            audible_alerts,
            start_in_dialog,
            speak_responses,
        )?;
        Controller::new(harness, interaction).run(config)?;
    } else {
        let harness = CodexHarness::spawn()?;
        let interaction = TerminalPort::new(speak, speak_responses, tts, audible_alerts);
        Controller::new(harness, interaction).run(config)?;
    }
    Ok(())
}

fn print_help() {
    println!(
        "voice-dev {}\n\nUSAGE:\n    voice-dev [--cwd PATH] [--voice] [--voice-engine ENGINE] [--wake-phrase PHRASE]\n              [--start-in-dialog] [--speak-responses|--no-speak-responses] [--no-speech]\n              [--tts-engine ENGINE] [--tts-voice NAME] [--kokoro-model MODEL]\n              [--kokoro-voice NAME|ID] [--kokoro-speed RATE] [--tts-program PATH]\n              [--tts-arg VALUE] [--audible-alerts] [--speak] [--read-only]\n    voice-dev --voice-doctor\n    voice-dev mcp\n    voice-dev codex-hook permission-request|stop\n\nVoice engines: auto (default), whisper, windows.\nTTS engines: auto (Kokoro when installed), kokoro, windows.\nKokoro models: v1_1 (default, lightweight) or v1_0 (optional 53-voice model).\nBell and chime alerts are silent unless --audible-alerts is set.\nThe first wake phrase starts a continuous dialog; say WAKE_PHRASE + 'go away' to close it.\nSpoken responses default on in voice mode. An external TTS program reads UTF-8 text from stdin.\nRun scripts/setup-wsl-voice.sh for local Whisper and scripts/setup-kokoro.sh for local neural speech.\nThe mcp subcommand exposes provider-neutral voice tools for Codex and future harness plugins.\nIn terminal mode, enter /quit to exit.",
        env!("CARGO_PKG_VERSION")
    );
}
