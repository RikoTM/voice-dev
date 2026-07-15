# voice-dev

`voice-dev` is a conversational companion for coding harnesses. The first target is Codex, but its core types intentionally do not mention Codex, microphones, or terminals.

The current milestone provides two ways to use the same local voice stack: the original standalone Codex companion and a provider-neutral MCP server that Codex can call from its normal interface. Local `whisper.cpp` transcription and local Kokoro neural speech are the preferred engines; the original Windows recognizer and voice remain available as zero-setup fallbacks.

## Run

Prerequisites:

- Rust 1.87 or newer
- An installed and authenticated `codex` CLI
- For voice mode in WSL: Windows PowerShell interop
- For voice through RDP: remote audio playback and recording enabled in the RDP client
- For native local transcription and streaming Kokoro playback: a Windows Rust toolchain (the setup scripts locate `cargo.exe` under `C:\Users`)

```sh
cargo run -- --cwd /path/to/project
```

## Use from Codex through MCP

Build and install the executable, then register its stdio MCP server with Codex:

```sh
cargo install --path . --force
codex mcp add voice-dev -- voice-dev mcp
```

Codex normally limits an MCP tool call to 60 seconds. Conversational listening intentionally remains inside one tool call across silent microphone windows, so add a longer timeout to the existing server table in `~/.codex/config.toml`:

```toml
[mcp_servers.voice-dev]
tool_timeout_sec = 3600
```

Keep the `command` and `args` values created by `codex mcp add` in that same table. The packaged plugin already supplies this timeout. Restart Codex after adding or changing the server. In the normal Codex terminal, start with a typed request such as:

```text
Enable voice mode with the v1_0 Kokoro model and the bf_emma voice, then tell me you are ready and listen for my response.
```

Codex can then use these MCP tools:

- `enable` and `disable` enter or leave conversational voice mode.
- `converse` speaks an update while listening for an interrupt or follow-up, stays active across silence by default, then returns the transcript to Codex as the next instruction.
- `listen` and `speak` provide one-way operations when a full conversational exchange is not appropriate.
- `configure` changes the recognition engine, TTS engine, Kokoro model/voice/speed, response narration, timeout, and audible-alert setting.
- `status` reports the current selection without initializing audio.

Audio remains local and the server still requires WSL/Windows interop. Bell and chime alerts remain off unless `audible_alerts` is enabled. The MCP process does not start Codex or handle its authentication; it is a child tool of the already-authenticated Codex session.

The repository also contains a Codex plugin package at `plugins/voice-dev`. Its `$voice` skill teaches Codex the conversational loop, while opt-in hooks provide concise exact-phrase voice approvals and read an otherwise-unspoken final response. The executable must be on `PATH` before using that package.

MCP is intentionally additive. `cargo run -- --voice` still starts the standalone companion, which currently has tighter control of active Codex turns: it can steer or interrupt a running App Server turn immediately and continuously multiplex keyboard and microphone input. An MCP server cannot inject a new user message or force the host to call a tool; Codex must reach a tool-call boundary. The `converse` call does support barge-in during its own speech playback.

Install the local Whisper runtime once. This builds a small Rust/WASAPI capture helper, downloads the official `whisper.cpp` Windows CLI, and verifies the 190 MB `small.en` quantized model:

```sh
./scripts/setup-wsl-voice.sh
```

Install local Kokoro speech once. This downloads verified official sherpa-onnx Windows binaries and the 147 MB quantized Kokoro model, then builds a persistent Rust playback helper. It does not install or use Python:

```sh
./scripts/setup-kokoro.sh
```

The lightweight `v1_1` model remains the default. Install the optional 53-voice `v1_0` model alongside it when you want voices such as `bf_emma` and `bf_isabella`:

```sh
./scripts/setup-kokoro.sh --with-v1-0
```

The optional archive is about 349 MB and occupies roughly 700 MB after extraction. Existing `v1_1` voices remain installed and selectable.

Both runtimes are installed in Windows local app data rather than committed to the repository. Once Kokoro is present, `--tts-engine auto` selects it instead of Windows `System.Speech`. Then run hands-free WSL voice mode:

```sh
cargo run -- --voice --cwd /path/to/project
```

Before the first run, check Windows/RDP audio and microphone routing:

```sh
cargo run -- --voice-doctor
```

The diagnostic prints the microphone state, active recognition engine, and installed TTS voices, then plays a chime and speaks a short sentence.

Say “Computer” followed by an instruction. The first wake phrase opens a continuous dialog:

```text
Computer, review the authentication module and propose the next improvement.
```

You can also say “Computer” by itself, wait for the listening prompt, and then dictate the instruction. Once the dialog is active, follow-up turns do not need the wake phrase:

```text
Computer, review the authentication module.
Add tests for the two failure cases you found.
Now implement the smaller fix.
```

The microphone remains available while Codex works and while a response is being spoken:

- Speak a follow-up while Codex is working to steer the active turn, for example “also cover the migration path.”
- Say “stop task,” “cancel task,” “interrupt,” or “stop working” to interrupt the active Codex turn.
- Start speaking while a response is being narrated to stop playback immediately; the utterance becomes the next instruction when the dialog is active.

The terminal remains available at the same time as the microphone in voice mode:

- Type an instruction at the listening prompt without saying the wake phrase.
- Type a follow-up while Codex is working to steer the active turn.
- Enter `/stop` while Codex is working to interrupt the active turn. A late `/stop` is safely ignored if the turn has already completed.
- Start typing while a response is being narrated to stop playback and submit the new instruction.
- Answer questions or approvals by voice, or enter a displayed choice number, id, or label in the terminal.

If a typed follow-up reaches the turn boundary just after Codex completes, it is retained as the next prompt instead of being sent to the completed turn. Terminal input takes precedence when terminal and microphone results arrive in the same polling cycle; the overlapping microphone result is discarded to avoid interpreting keyboard noise as speech.

The native capture helper reports speech onset before Whisper finishes transcription, so narration can stop without waiting for the transcript. Headphones or RDP echo cancellation are recommended if speaker output is feeding back into the microphone.

Dialog controls deliberately require the wake phrase:

- “Computer, go away,” “Computer, stop listening,” or “Computer, end dialog” closes the dialog and returns to wake-word mode.
- “Computer, start dialog” opens a dialog without submitting an instruction.
- “Computer, quit voice dev” exits the companion completely.

When the dialog is closed, ambient speech without the wake phrase is ignored. Use `--start-in-dialog` to begin listening conversationally as soon as the session starts.

When Codex requests a command or file approval, voice mode says only “Codex needs approval.” You can respond directly with “approve once,” “deny,” or “stop task.” Say “what needs approval?”, “what am I approving?”, or “details” to hear the command and reason before deciding.

Codex responses are spoken by default in voice mode. The spoken form is capped at 2,000 characters; longer responses remain visible in the terminal. Control response narration independently from other spoken alerts:

```sh
# Keep alert speech, but do not read Codex responses.
cargo run -- --voice --no-speak-responses

# Silence ordinary speech but still read Codex responses.
cargo run -- --voice --no-speech --speak-responses
```

The preferred WSL adapter captures the default Windows/RDP microphone with a Rust WASAPI helper, detects speech onset and the end of the utterance, converts it to 16 kHz mono audio, and transcribes it locally with `whisper.cpp`. Audio is deleted after transcription and is not sent to a cloud speech service. During an active turn, ordinary speech steers Codex and explicit stop phrases interrupt it.

If the Whisper runtime is absent, `--voice-engine auto` falls back to the installed Windows recognizer. Use `--voice-engine whisper` to require Whisper or `--voice-engine windows` to force the legacy recognizer.

Bell and chime alerts are silent by default. Use `--audible-alerts` to enable the terminal bell and Windows/RDP alert sounds. Spoken summaries are controlled separately; use `--no-speech` to disable them.

The default Kokoro `v1_1` model offers three English voices: `af_maple` (default), `af_sol`, and British female `bf_vale`. Numeric speaker IDs `0-102` can select its other speakers:

```sh
cargo run -- --voice --tts-engine kokoro --kokoro-voice af_sol
cargo run -- --voice --kokoro-voice bf_vale --kokoro-speed 1.1
```

The optional `v1_0` profile provides 53 voices and defaults to `af_heart`. Select a model and voice together:

```sh
cargo run -- --voice --kokoro-model v1_0 --kokoro-voice bf_emma
cargo run -- --voice --kokoro-model v1_0 --kokoro-voice bf_isabella
```

Voice names and numeric IDs are validated against the selected model. In particular, IDs `21` and `22` mean Emma and Isabella only under `v1_0`; the application will not silently reinterpret their names under `v1_1`. You can sample a voice without starting Codex:

```sh
cargo run -- --voice-doctor --kokoro-model v1_0 --kokoro-voice bf_emma
```

Use `--tts-engine windows` to force the zero-install Windows voice. Select an installed Windows voice, for example:

```sh
cargo run -- --voice --tts-engine windows --tts-voice "Microsoft Zira Desktop"
```

For another speech engine, `--tts-program PATH` launches an executable directly, passes any repeated `--tts-arg VALUE` arguments, and writes UTF-8 text to its standard input. The program must play the speech synchronously and exit when playback finishes. No shell is involved.

```sh
cargo run -- --voice \
  --tts-program /path/to/local-tts-player \
  --tts-arg /path/to/voice-model
```

See [docs/tts.md](docs/tts.md) for local neural and OpenAI-backed options.

For RDP, enable both directions before connecting:

```text
Show Options → Local Resources → Remote audio → Settings
  Remote audio playback: Play on this computer
  Remote audio recording: Record from this computer
```

Voice approvals accept only the exact phrases “approve once,” “deny,” and “stop task.” The terminal displays the full operation and every choice returned by Codex, including a session-wide choice when one is offered. Session-wide approval remains unavailable through voice until the safe-approval phase adds stronger authorization.

Other options:

- `--wake-phrase "hey computer"` changes the phrase.
- `--start-in-dialog` starts in continuous dialog mode without waiting for the first wake phrase.
- `--speak-responses` reads Codex responses; it is the voice-mode default.
- `--no-speak-responses` keeps completion alerts without reading response content.
- `--voice-engine auto|whisper|windows` selects transcription.
- `--no-speech` disables spoken summaries and response narration.
- `--audible-alerts` enables terminal bell and Windows/RDP chime sounds; they default off.
- `--tts-engine auto|kokoro|windows` selects speech synthesis; auto prefers installed Kokoro.
- `--kokoro-model v1_1|v1_0` selects the lightweight default or optional 53-voice model.
- `--kokoro-voice NAME|ID` selects a speaker validated against the selected model.
- `--kokoro-speed 0.5..2.0` changes Kokoro's speaking rate.
- `--tts-voice NAME` chooses an installed Windows voice; `--voice-doctor` lists them.
- `--tts-program PATH` and repeated `--tts-arg VALUE` use an external synchronous TTS player.
- `--speak` enables operating-system speech in terminal mode.
- `--read-only` prevents workspace edits.
- `/quit` exits terminal or voice mode when entered at the listening prompt.
- `/stop` interrupts an active turn when entered while Codex is working.

## Architecture

```text
                       +----------------------+
local voice (WSL) ---->|                      |----------> Codex App Server
terminal ------------->| conversation control|            Claude adapter (later)
remote client (later)->|                      |
                       +----------------------+
```

- `Harness` translates a provider protocol into provider-neutral events.
- `InteractionPort` supplies user instructions, active-turn steering, attention responses, and notifications.
- `Controller` owns the conversation without knowing whether either side is local or remote.
- `CodexHarness` is the first provider adapter and communicates over JSON-RPC/JSONL.
- `LocalVoicePort` selects a speech recognizer behind a private backend interface. The WSL Whisper path uses a Windows CPAL/WASAPI capture helper plus the official `whisper.cpp` CLI; System.Speech is the fallback.
- Installed native runtimes are discovered directly under Windows local app data. PowerShell remains only for setup, diagnostics, alert WAVs, and the legacy Windows speech fallbacks; the normal Whisper + Kokoro path uses the Rust Windows helpers directly.

See [docs/roadmap.md](docs/roadmap.md) for the voice, Claude, and remote phases.

## Safety defaults

- Codex runs in `workspace-write` with `on-request` approvals by default.
- Approval requests are rendered separately from conversational questions.
- The terminal adapter distinguishes one-time, session, deny, and cancel decisions.
- Voice approval accepts an exact phrase such as “approve once,” never a generic “yes.”
- Session-wide approval is withheld from the voice port.
- A future remote relay will not expose Codex App Server directly to the internet.
