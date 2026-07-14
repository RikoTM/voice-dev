# Speech output options

`voice-dev` separates speech policy from the speech engine. Spoken alerts and spoken Codex responses can be enabled independently, while every engine must finish playback before the microphone reopens.

## Kokoro local neural speech

Kokoro is the preferred backend. Install it once from WSL:

```sh
./scripts/setup-kokoro.sh
```

The installer downloads the official [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) 1.13.4 Windows x64 runtime and the [quantized `kokoro-multi-lang-v1_1` model](https://k2-fsa.github.io/sherpa/onnx/tts/pretrained_models/kokoro.html), verifies both SHA-256 checksums, and extracts them under `%LOCALAPPDATA%\voice-dev\kokoro`. It uses no Python, sends no speech text to a service, and has no per-request fee.

After installation, the default `--tts-engine auto` selects Kokoro. You can require it explicitly, choose a voice, and adjust speed:

```sh
cargo run -- --voice --tts-engine kokoro
cargo run -- --voice --kokoro-voice af_sol --kokoro-speed 1.1
```

The English voice names are `af_maple` (default), `af_sol`, and `bf_vale`. Numeric IDs `0-102` are accepted for the model's full speaker set. Speed accepts `0.5-2.0`, where larger values speak faster.

At runtime, the Rust application invokes sherpa-onnx directly without a shell, writes a temporary WAV, plays it synchronously through Windows, and deletes it before reopening the microphone. Set `VOICE_DEV_KOKORO_EXE` or `VOICE_DEV_KOKORO_MODEL_DIR` only when using a custom installation.

## Windows voices

The zero-install fallback uses Windows `System.Speech`. Force it and list installed voices with:

```sh
cargo run -- --voice-doctor
cargo run -- --voice --tts-engine windows
```

Select one with `--tts-voice`, for example `Microsoft Zira Desktop`. These voices are free and local, but they are older and less natural than current neural speech engines.

## External local engine

`--tts-program PATH` launches a program without a shell, sends UTF-8 text through standard input, and waits for it to exit. Repeat `--tts-arg VALUE` for fixed arguments. The program is responsible for generating and playing audio synchronously. A non-zero exit is reported as an interaction error.

[Piper](https://github.com/rhasspy/piper) is another efficient local option, although the original repository is archived and development moved to a GPL successor. Individual Piper voice-model licenses must be checked separately.

## OpenAI speech

OpenAI exposes speech generation through the Audio API. It requires an OpenAI API key and API billing, which is separate from a ChatGPT or Codex subscription. It is therefore an optional cloud backend rather than the default.

Current model availability and prices can change; verify the [OpenAI speech model catalog](https://developers.openai.com/api/docs/models) and [API billing documentation](https://help.openai.com/en/articles/8156019) before enabling it. API-generated speech also sends the text being spoken to OpenAI, unlike the local engines.
