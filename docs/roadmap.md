# Delivery roadmap

Each phase is developed on its own `phase/NN-name` branch and ends with at least one verified commit. A later phase branches from the completed prior phase so each milestone remains independently inspectable.

## Phase 1 — Codex protocol foundation

Branch: `phase/01-codex-protocol`

Status: complete

Scope:

- Provider-neutral controller, session, event, attention, and interaction-port types.
- Codex App Server threads and turns over JSON-RPC/JSONL.
- Streamed output, user questions, command approvals, and file approvals.
- Terminal interaction port, terminal bell, and optional operating-system speech.

Acceptance criteria:

- A real Codex turn starts and completes through App Server.
- Follow-up instructions retain the same Codex thread.
- The controller contains no Codex-specific or terminal-specific behavior.
- Unit tests, formatting, and linting pass.

## Phase 2 — Local voice loop

Branch: `phase/02-local-voice`

Increment branches: `phase/02-dialog-mode`, `phase/02-kokoro-tts`, `phase/02-kokoro-model-profiles`, `phase/02-multimodal-console`, `phase/02-codex-plugin`

Interaction increment branch: `phase/02-barge-in`

Status: implemented and verified

Scope:

- Add `LocalVoicePort` behind the existing `InteractionPort` boundary.
- Support the current WSL/Windows environment first, including Windows microphone and audio routing.
- Listen for a configurable wake phrase such as “computer.”
- Transcribe a complete instruction, submit it, and keep a cancellable listener available while Codex works.
- Play distinct completion, attention, and error alerts.
- Capture the Windows/RDP default microphone through a small Rust CPAL/WASAPI helper.
- Prefer local `whisper.cpp` transcription with a verified quantized English model, while preserving the Windows recognizer as a zero-setup fallback.
- Keep recognition and speech output replaceable without controller changes.
- Treat the first wake phrase as the start of a continuous dialog so follow-up turns do not need the wake phrase.
- Require the wake phrase for dialog controls such as start, go away, stop listening, and quit.
- Stream Kokoro samples through a persistent native helper and reopen the microphone immediately for response barge-in.
- Steer an active Codex turn with ordinary dialog speech and interrupt it with an explicit stop phrase.
- Announce approval requests concisely and disclose the command/reason only when asked.
- Allow Codex response narration to be enabled independently from other spoken alerts.
- Support an external TTS program over a simple UTF-8 standard-input contract.
- Prefer local Kokoro neural speech through a pinned, checksum-verified, Python-free sherpa-onnx runtime.
- Keep the lightweight Kokoro `v1_1` model as the default while allowing the 53-voice `v1_0` profile to be installed and selected alongside it.
- Validate speaker names and numeric IDs against the selected model so IDs cannot silently change meaning.
- Keep terminal and microphone input active concurrently in voice mode.
- Let terminal text start a turn, steer an active turn, interrupt with `/stop`, and answer questions or approvals without disabling voice input.
- Prefer terminal input when it overlaps a microphone result so keyboard noise cannot become a stale spoken instruction.
- Preserve input received at a completion boundary as the next turn instead of steering a turn Codex has already completed.

Acceptance criteria:

- A user can wake the companion and submit an instruction without pressing a button.
- Ambient speech without the wake phrase is ignored.
- While the harness is working, dialog speech can steer the active turn and an explicit stop phrase interrupts it.
- The completion alert is audible from WSL through the Windows/RDP audio path.
- Terminal mode remains available as a diagnostic fallback.
- A dialog can be opened and closed entirely by voice without terminating the Codex session.
- Closing a dialog returns to wake-word filtering; it does not exit the companion.
- Kokoro speech follows Windows/RDP audio routing, begins before full synthesis completes, and stops when new speech begins.
- A user can alternate between terminal and voice input within one session, including while Codex is working.
- Terminal approval prompts show the operation and all choices; voice retains its narrower safety policy.

Implemented local transcription pipeline:

1. Capture the Windows default input with CPAL/WASAPI.
2. Use an RMS speech boundary detector with pre-roll and silence timeout.
3. Downmix and resample to 16 kHz mono PCM.
4. Transcribe locally with the official prebuilt `whisper.cpp` CLI and `small.en-q5_1` model.
5. Detect the wake phrase from the local transcript.

Local Kokoro neural speech is implemented through the official sherpa-onnx Windows x64 runtime and a persistent Rust/CPAL helper. `scripts/setup-kokoro.sh` installs pinned, checksum-verified artifacts without Python; `--with-v1-0` adds the optional 53-voice model beside the lightweight default. `--tts-engine auto` prefers Kokoro when the selected model is installed. The model is loaded once, audio samples are played incrementally, and new speech cancels generation/playback. `--kokoro-model`, `--kokoro-voice`, and `--kokoro-speed` configure it, while Windows `System.Speech` and the generic external-program contract remain available as fallbacks.

Bell and chime alerts default to silent. `--audible-alerts` enables them independently from spoken alerts and response narration.

Voice mode also runs a background terminal reader. Typed prompts bypass wake-word filtering, typed text during a turn uses Codex steering, and `/stop` requests interruption. The controller drains already-pending harness completion events before polling either input source, preventing buffered terminal input from being applied to a turn that has already ended.

The `phase/02-codex-plugin` increment adds an additive stdio MCP mode without removing the standalone App Server companion. Its reusable voice service exposes enable, disable, converse, listen, speak, configure, and status tools. The primary `converse` operation speaks a concise Codex update, listens concurrently so the user can interrupt playback, stays within the tool call across silent capture windows, and returns the transcript as the next host instruction. A packaged Codex skill describes that loop, while Codex-specific permission and stop hooks remain isolated under an integration boundary. This preserves a provider-neutral MCP/audio core for a later Claude plugin.

MCP cannot unsolicitedly inject a prompt or interrupt an arbitrary host turn, so the standalone companion remains the most capable local steering path. The plugin uses host-driven tool calls and hooks for the normal Codex interface; a later remote transport can front the same voice-service boundary without publishing Codex App Server itself.

## Phase 3 — Codex progress and checkpoints

Branch: `phase/03-codex-checkpoints`

Status: planned

Scope:

- Add configurable elapsed-time checkpoints while a Codex turn is running.
- Announce completion, failure, and attention requests immediately regardless of the checkpoint cadence.
- Include elapsed time and the latest concise Codex status in a checkpoint without reading the full streamed response aloud.
- Allow a user to disable checkpoints or choose a practical interval from the command line.
- Keep notification timing in the controller/interaction boundary rather than the Codex protocol adapter.

Acceptance criteria:

- A long-running Codex turn produces an audible checkpoint at the configured interval.
- Checkpoints do not interrupt or restart the active Codex turn.
- A completion or permission request alerts immediately rather than waiting for the next checkpoint.
- The same behavior works in terminal and local voice modes.

## Phase 4 — Codex session resilience

Branch: `phase/04-codex-session-resilience`

Status: planned

Scope:

- Persist the active repository, Codex thread identifier, and companion session metadata locally.
- Resume an existing Codex thread after restarting the companion.
- Detect an unexpected App Server exit and provide a clear recovery path.
- Add explicit new-session, resume-session, and forget-session controls.
- Preserve provider-neutral session storage so another harness can adopt it later.

Acceptance criteria:

- Restarting `voice-dev` can resume the selected Codex conversation.
- A stale or unavailable thread fails safely and offers a new session without losing local metadata.
- Session data never stores ChatGPT credentials or App Server authentication material.

## Phase 5 — Safe vocal approvals

Branch: `phase/05-safe-voice-approvals`

Status: planned

Scope:

- Read back a concise operation description before accepting a voice decision.
- Require exact phrases such as “approve once,” “deny,” or “stop task.”
- Keep conversation confirmation separate from tool authorization.
- Classify sensitive operations and require keyboard or authenticated-device confirmation.
- Record an audit trail of the recognized approval phrase and operation.

Acceptance criteria:

- A generic “yes” can never approve a tool operation.
- Voice approvals default to one operation, never permanent access.
- Destructive, credential, publish, deployment, and broad-permission operations cannot be approved by voice.

## Phase 6 — Remote conversation

Branch: `phase/06-remote-control`

Status: planned

Add a `RemoteInteractionPort` and a phone-friendly web/PWA client:

```text
phone microphone
      |
      | encrypted WebSocket + short-lived pairing token
      v
outbound companion connection on workstation
      |
      v
conversation controller -> selected harness
```

The workstation companion makes an outbound connection to a relay, allowing operation behind NAT without opening an inbound port. The remote client supplies wake/push-to-talk modes, streamed status, push notifications, spoken summaries, and explicit approval controls.

Security requirements:

- Pair devices locally with a short-lived QR code or one-time code.
- Use end-to-end encryption in addition to transport TLS.
- Bind each session to an explicit workstation and repository.
- Show exact command/file approval details on the remote client.
- Require device authentication for approvals and prohibit high-risk approvals by voice.
- Keep Codex App Server on local stdio or loopback; never publish it through the relay.
- Provide immediate revoke, mute, stop-task, and disconnect controls.

Acceptance criteria:

- A paired phone can start and continue a workstation session away from the computer.
- The phone receives a notification when the harness completes or needs input.
- Disconnecting the relay does not expose or terminate the local harness session.

This provides a `/rc`-style experience while keeping the companion—not the coding harness—as the remote security boundary.

## Phase 7 — Daily-use polish

Branch: `phase/07-daily-use`

Status: planned

Scope:

- System tray/menu, startup service, microphone indicator, and immediate mute control.
- Audio-device selection, echo suppression, barge-in behavior, and sleep/resume recovery.
- Configurable wake phrase, voices, time checkpoints, repositories, and provider defaults.
- Packaging and upgrade paths for Windows/WSL, macOS, and Linux.

Acceptance criteria:

- The companion can run throughout a normal workday without accumulating stale sessions or audio processes.
- Microphone state and the active repository are always visible.
- Crash recovery and computer sleep do not lose the conversation mapping.

## Phase 8 — Additional harness adapters

Branch: `phase/08-harness-adapters`

Status: deferred

Codex remains the only active harness target through the preceding phases. Once its local and remote conversational workflows are mature, add other harnesses behind the existing `Harness` trait, beginning with Claude Code.

Scope:

- Add `ClaudeHarness` without changing the controller or interaction ports.
- Prefer Claude Code's supported streaming interface and hooks so its existing authentication can be reused.
- Normalize completion, failure, question, permission, progress, cancellation, and session-resume behavior.
- Document capability differences rather than forcing false parity between harnesses.

Acceptance criteria:

- The same local and remote interaction ports can select Codex or Claude.
- Follow-up turns resume the correct provider session.
- Provider-specific payloads do not escape their harness adapter.
