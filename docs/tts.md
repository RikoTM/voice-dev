# Speech output options

`voice-dev` separates speech policy from the speech engine. Spoken alerts and spoken Codex responses can be enabled independently. In voice mode, response playback is asynchronous: the microphone reopens immediately and speech onset cancels the narration.

## Kokoro local neural speech

Kokoro is the preferred backend. Install it once from WSL:

```sh
./scripts/setup-kokoro.sh
```

The installer downloads the official [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) 1.13.4 Windows x64 runtime and the [quantized `kokoro-multi-lang-v1_1` model](https://k2-fsa.github.io/sherpa/onnx/tts/pretrained_models/kokoro.html), verifies both SHA-256 checksums, and extracts them under `%LOCALAPPDATA%\voice-dev\kokoro`. It uses no Python, sends no speech text to a service, and has no per-request fee.

Install the larger Kokoro `v1_0` profile alongside it for 53 named voices:

```sh
./scripts/setup-kokoro.sh --with-v1-0
```

Both archives are pinned to the SHA-256 digest reported by their official GitHub release assets. The optional `v1_0` archive is about 349 MB and occupies roughly 700 MB unpacked.

After installation, the default `--tts-engine auto` selects Kokoro. You can require it explicitly, choose a voice, and adjust speed:

```sh
cargo run -- --voice --tts-engine kokoro
cargo run -- --voice --kokoro-voice af_sol --kokoro-speed 1.1
cargo run -- --voice --kokoro-model v1_0 --kokoro-voice bf_emma
cargo run -- --voice --kokoro-model v1_0 --kokoro-voice bf_isabella
```

The lightweight `v1_1` English voice names are `af_maple` (default), `af_sol`, and `bf_vale`; numeric IDs `0-102` cover its full speaker set. The optional `v1_0` profile defaults to `af_heart`, accepts all 53 official speaker names, and limits numeric IDs to `0-52`. In `v1_0`, `bf_emma` is ID 21 and `bf_isabella` is ID 22. Speed accepts `0.5-2.0`, where larger values speak faster.

Names and numeric ranges are model-aware because speaker IDs are not portable between model releases. Use `--voice-doctor` with the same model options to sample a voice without opening a Codex session.

At runtime, the application keeps a native Windows Rust helper alive so the selected Kokoro model is loaded once. The helper discovers either `model.int8.onnx` or `model.onnx`, calls the sherpa-onnx C API, receives generated samples incrementally, resamples them to the RDP/default Windows output device, and starts playback before synthesis of the full response finishes. A cancellation message stops generation and clears queued audio when the microphone detects speech. No shell or PowerShell process participates in this normal Kokoro path.

If the streaming helper is missing from an older installation, `voice-dev` retains the previous sherpa-onnx CLI/WAV path as a compatibility fallback. Re-run `scripts/setup-kokoro.sh` to install the streaming helper. Set `VOICE_DEV_KOKORO_STREAMER_EXE`, `VOICE_DEV_KOKORO_EXE`, or `VOICE_DEV_KOKORO_MODEL_DIR` only for a custom installation.

## Windows voices

The zero-install fallback uses Windows `System.Speech`. Force it and list installed voices with:

```sh
cargo run -- --voice-doctor
cargo run -- --voice --tts-engine windows
```

Select one with `--tts-voice`, for example `Microsoft Zira Desktop`. These voices are free and local, but they are older and less natural than current neural speech engines.

## External local engine

`--tts-program PATH` launches a program without a shell and sends UTF-8 text through standard input. Repeat `--tts-arg VALUE` for fixed arguments. The process is terminated when narration is interrupted. A non-zero exit is reported as an interaction error.

[Piper](https://github.com/rhasspy/piper) is another efficient local option, although the original repository is archived and development moved to a GPL successor. Individual Piper voice-model licenses must be checked separately.

## OpenAI speech

OpenAI exposes speech generation through the Audio API. It requires an OpenAI API key and API billing, which is separate from a ChatGPT or Codex subscription. It is therefore an optional cloud backend rather than the default.

Current model availability and prices can change; verify the [OpenAI speech model catalog](https://developers.openai.com/api/docs/models) and [API billing documentation](https://help.openai.com/en/articles/8156019) before enabling it. API-generated speech also sends the text being spoken to OpenAI, unlike the local engines.
