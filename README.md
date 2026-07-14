# voice-dev

`voice-dev` is a conversational companion for coding harnesses. The first target is Codex, but its core types intentionally do not mention Codex, microphones, or terminals.

The current milestone adds a hands-free WSL/Windows voice loop to the Codex App Server foundation. Terminal mode remains available for diagnostics and environments without a supported speech engine.

## Run

Prerequisites:

- Rust 1.87 or newer
- An installed and authenticated `codex` CLI
- For voice mode in WSL: Windows PowerShell interop and a Windows System.Speech recognizer
- For voice through RDP: remote audio playback and recording enabled in the RDP client

```sh
cargo run -- --cwd /path/to/project
```

For hands-free WSL voice mode:

```sh
cargo run -- --voice --cwd /path/to/project
```

Before the first run, check Windows/RDP audio and microphone routing:

```sh
cargo run -- --voice-doctor
```

The diagnostic should print `recognizer=…`, `microphone=ready`, play a chime, and speak a short sentence.

Say “Computer” followed by an instruction:

```text
Computer, review the authentication module and propose the next improvement.
```

You can also say “Computer” by itself, wait for the listening prompt, and then dictate the instruction. Ambient speech without the wake phrase is ignored. Say “Computer, stop listening” to exit.

The current WSL adapter uses the installed Windows speech recognizer. It starts recognition only while the companion is waiting for an instruction or explicit feedback; it is not recording while Codex works. Completion, attention, and error sounds plus spoken summaries are routed through Windows so they follow RDP audio redirection.

For RDP, enable both directions before connecting:

```text
Show Options → Local Resources → Remote audio → Settings
  Remote audio playback: Play on this computer
  Remote audio recording: Record from this computer
```

Voice approvals accept only the exact phrases “approve once,” “deny,” and “stop task.” Session-wide approval remains terminal-only until the safe-approval phase adds stronger authorization.

Other options:

- `--wake-phrase "hey computer"` changes the phrase.
- `--speak` enables operating-system speech in terminal mode.
- `--read-only` prevents workspace edits.
- `/quit` exits terminal mode.

## Architecture

```text
                       +----------------------+
local voice (WSL) ---->|                      |----------> Codex App Server
terminal ------------->| conversation control|            Claude adapter (later)
remote client (later)->|                      |
                       +----------------------+
```

- `Harness` translates a provider protocol into provider-neutral events.
- `InteractionPort` supplies user instructions, attention responses, and notifications.
- `Controller` owns the conversation without knowing whether either side is local or remote.
- `CodexHarness` is the first provider adapter and communicates over JSON-RPC/JSONL.
- `LocalVoicePort` currently uses Windows System.Speech from WSL; a portable CPAL/Whisper engine can replace it behind the same boundary.

See [docs/roadmap.md](docs/roadmap.md) for the voice, Claude, and remote phases.

## Safety defaults

- Codex runs in `workspace-write` with `on-request` approvals by default.
- Approval requests are rendered separately from conversational questions.
- The terminal adapter distinguishes one-time, session, deny, and cancel decisions.
- Voice approval accepts an exact phrase such as “approve once,” never a generic “yes.”
- Session-wide approval is withheld from the voice port.
- A future remote relay will not expose Codex App Server directly to the internet.
