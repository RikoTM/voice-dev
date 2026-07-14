use std::env;
use std::path::PathBuf;
use std::process::ExitCode;
use voice_dev::controller::Controller;
use voice_dev::domain::{SandboxMode, SessionConfig};
use voice_dev::harness::codex::CodexHarness;
use voice_dev::interaction::{run_wsl_voice_doctor, LocalVoicePort, TerminalPort, VoiceEngine};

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
    let mut cwd = env::current_dir()?;
    let mut speak = false;
    let mut voice = false;
    let mut wake_phrase = "computer".to_owned();
    let mut voice_engine = VoiceEngine::Auto;
    let mut voice_speech = true;
    let mut tts_voice = None;
    let mut start_in_dialog = false;
    let mut voice_doctor = false;
    let mut sandbox = SandboxMode::WorkspaceWrite;
    let mut args = env::args().skip(1);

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
            "--no-speech" => voice_speech = false,
            "--start-in-dialog" => start_in_dialog = true,
            "--tts-voice" => {
                tts_voice = Some(args.next().ok_or("--tts-voice requires a name")?);
            }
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

    if voice_doctor {
        run_wsl_voice_doctor()?;
        return Ok(());
    }

    let config = SessionConfig { cwd, sandbox };
    if voice {
        let harness = CodexHarness::spawn()?;
        let interaction = LocalVoicePort::wsl(
            wake_phrase,
            voice_engine,
            voice_speech,
            tts_voice,
            start_in_dialog,
        )?;
        Controller::new(harness, interaction).run(config)?;
    } else {
        let harness = CodexHarness::spawn()?;
        let interaction = TerminalPort::new(speak);
        Controller::new(harness, interaction).run(config)?;
    }
    Ok(())
}

fn print_help() {
    println!(
        "voice-dev {}\n\nUSAGE:\n    voice-dev [--cwd PATH] [--voice] [--voice-engine ENGINE] [--wake-phrase PHRASE]\n              [--start-in-dialog] [--no-speech] [--tts-voice NAME] [--speak] [--read-only]\n    voice-dev --voice-doctor\n\nVoice engines: auto (default), whisper, windows.\nThe first wake phrase starts a continuous dialog; say WAKE_PHRASE + 'go away' to close it.\nRun scripts/setup-wsl-voice.sh once to install the higher-quality local Whisper engine.\nIn terminal mode, enter /quit to exit.",
        env!("CARGO_PKG_VERSION")
    );
}
