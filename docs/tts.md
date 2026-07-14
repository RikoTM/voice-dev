# Speech output options

`voice-dev` separates speech policy from the speech engine. Spoken alerts and spoken Codex responses can be enabled independently, while every engine must finish playback before the microphone reopens.

## Windows voices

The zero-install backend uses Windows `System.Speech`. List installed voices with:

```sh
cargo run -- --voice-doctor
```

Select one with `--tts-voice`, for example `Microsoft Zira Desktop`. These voices are free and local, but they are older and less natural than current neural speech engines.

## External local engine

`--tts-program PATH` launches a program without a shell, sends UTF-8 text through standard input, and waits for it to exit. Repeat `--tts-arg VALUE` for fixed arguments. The program is responsible for generating and playing audio synchronously. A non-zero exit is reported as an interaction error.

The recommended future bundled backend is [Kokoro-82M](https://github.com/hexgrad/kokoro) through [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx). Kokoro has Apache-licensed weights, while sherpa-onnx supports Kokoro TTS, Windows x64, and a Rust API. This route is local after model installation and does not require Python or per-request fees.

[Piper](https://github.com/rhasspy/piper) is another efficient local option, although the original repository is archived and development moved to a GPL successor. Individual Piper voice-model licenses must be checked separately.

## OpenAI speech

OpenAI exposes speech generation through the Audio API. It requires an OpenAI API key and API billing, which is separate from a ChatGPT or Codex subscription. It is therefore an optional cloud backend rather than the default.

Current model availability and prices can change; verify the [OpenAI speech model catalog](https://developers.openai.com/api/docs/models) and [API billing documentation](https://help.openai.com/en/articles/8156019) before enabling it. API-generated speech also sends the text being spoken to OpenAI, unlike the local engines.
