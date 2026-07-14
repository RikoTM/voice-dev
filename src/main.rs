use std::env;
use std::path::PathBuf;
use std::process::ExitCode;
use voice_dev::controller::Controller;
use voice_dev::domain::{SandboxMode, SessionConfig};
use voice_dev::harness::codex::CodexHarness;
use voice_dev::interaction::TerminalPort;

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
    let mut sandbox = SandboxMode::WorkspaceWrite;
    let mut args = env::args().skip(1);

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--cwd" => {
                cwd = PathBuf::from(args.next().ok_or("--cwd requires a path")?);
            }
            "--speak" => speak = true,
            "--read-only" => sandbox = SandboxMode::ReadOnly,
            "--help" | "-h" => {
                print_help();
                return Ok(());
            }
            unknown => return Err(format!("unknown argument: {unknown}").into()),
        }
    }

    let harness = CodexHarness::spawn()?;
    let interaction = TerminalPort::new(speak);
    let mut controller = Controller::new(harness, interaction);
    controller.run(SessionConfig { cwd, sandbox })?;
    Ok(())
}

fn print_help() {
    println!(
        "voice-dev {}\n\nUSAGE:\n    voice-dev [--cwd PATH] [--speak] [--read-only]\n\nThe terminal port is the first interaction adapter. Enter /quit to exit.",
        env!("CARGO_PKG_VERSION")
    );
}
