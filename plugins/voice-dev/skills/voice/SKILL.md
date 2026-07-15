---
name: voice
description: Enable and operate a continuous spoken conversation with the user through the Voice Dev MCP tools. Use when the user asks to start voice mode, talk with Codex, continue by voice, listen for instructions, or speak progress and results aloud.
---

# Voice

Use the `voice-dev` MCP server as a provider-neutral audio channel. The coding task still belongs to Codex; the MCP server only speaks, listens, and returns transcripts.

## Start and continue

1. Call `enable` once when the user requests voice mode. Pass configuration only when requested; otherwise retain the local defaults.
2. Work normally until a user-facing response, question, checkpoint, or result is ready.
3. Call `converse` with a concise spoken version of that response.
4. If the result is `heard`, treat `transcript` exactly as the user's next instruction and continue the task.
5. Repeat from step 2 while voice mode remains enabled.

Do not merely repeat the transcript back. Act on it as normal user input. Keep spoken messages shorter than the full terminal response when detail is available on screen.

## Tool selection

- Prefer `converse` for ordinary back-and-forth because it speaks and begins listening together, allowing speech to interrupt playback. Its default continuous mode stays inside the tool call across silent capture windows until the user speaks.
- Use `speak` for an announcement that needs no immediate response.
- Use `listen` only when Codex has nothing to say first.
- Use `status` to inspect configuration without initializing audio.
- Use `configure` to change transcription, speech, voice, timeout, narration, or alert preferences.
- Call `disable` when the user asks to leave voice mode.

If `converse` reports `dialog-ended`, do not call it again until the user explicitly re-enables voice mode. A `no-speech` result occurs only when `continuous_listening` was explicitly disabled; do not disable it for an ordinary conversation.

## Safety

Voice approval is deliberately stricter than normal conversation. Never treat generic agreement such as “yes,” “okay,” or “go ahead” as authorization. The approval hook accepts explicit approval and denial phrases and otherwise leaves the normal Codex approval interface available.
