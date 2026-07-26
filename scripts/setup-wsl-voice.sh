#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
WINDOWS_TARGET="$ROOT/.voice-dev/windows-target"
CAPTURE_MANIFEST="$ROOT/tools/windows-capture/Cargo.toml"
WHISPER_VERSION="v1.8.6"
WHISPER_URL="https://github.com/ggml-org/whisper.cpp/releases/download/$WHISPER_VERSION/whisper-bin-x64.zip"
MODEL_URL="https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.en-q5_1.bin"
MODEL_SHA256="bfdff4894dcb76bbf647d56263ea2a96645423f1669176f4844a1bf8e478ad30"
WINDOWS_CARGO="${VOICE_DEV_WINDOWS_CARGO:-}"

if [[ -z "${WSL_INTEROP:-}" ]]; then
  echo "This setup currently targets WSL with Windows interoperability." >&2
  exit 1
fi

WINDOWS_RUNTIME="$(powershell.exe -NoProfile -NonInteractive -Command \
  "[Console]::Out.Write(\$env:LOCALAPPDATA + '\voice-dev')" | tr -d '\r')"
RUNTIME="$(wslpath -u "$WINDOWS_RUNTIME")"
WHISPER_ZIP="$RUNTIME/whisper-bin-x64.zip"
MODEL="$RUNTIME/models/ggml-small.en-q5_1.bin"
if [[ -z "$WINDOWS_CARGO" ]]; then
  for candidate in /mnt/c/Users/*/.cargo/bin/cargo.exe; do
    if [[ -x "$candidate" ]]; then
      WINDOWS_CARGO="$candidate"
      break
    fi
  done
fi
if [[ -z "$WINDOWS_CARGO" || ! -x "$WINDOWS_CARGO" ]]; then
  echo "A Windows Rust toolchain was not found under C:\\Users." >&2
  echo "Set VOICE_DEV_WINDOWS_CARGO to the WSL path of cargo.exe." >&2
  exit 1
fi

mkdir -p "$RUNTIME/whisper" "$RUNTIME/models" "$WINDOWS_TARGET"

echo "Building the Windows microphone capture helper..."
"$WINDOWS_CARGO" build --release \
  --manifest-path "$(wslpath -w "$CAPTURE_MANIFEST")" \
  --target-dir "$(wslpath -w "$WINDOWS_TARGET")"
cp "$WINDOWS_TARGET/release/voice-dev-capture.exe" "$RUNTIME/voice-dev-capture.exe"
chmod +x "$RUNTIME/voice-dev-capture.exe"

if [[ ! -x "$RUNTIME/whisper/whisper-cli.exe" ]]; then
  echo "Downloading whisper.cpp $WHISPER_VERSION..."
  curl --fail --location --progress-bar "$WHISPER_URL" --output "$WHISPER_ZIP"
  powershell.exe -NoProfile -NonInteractive -Command \
    "Expand-Archive -LiteralPath '$WINDOWS_RUNTIME\whisper-bin-x64.zip' -DestinationPath '$WINDOWS_RUNTIME\whisper-unpack' -Force"
  cp "$RUNTIME/whisper-unpack/Release/"* "$RUNTIME/whisper/"
  chmod +x "$RUNTIME/whisper/"*.exe
fi

if [[ ! -f "$MODEL" ]]; then
  echo "Downloading the local Whisper small.en q5 model (190 MB)..."
  curl --fail --location --progress-bar "$MODEL_URL" --output "$MODEL"
fi

echo "$MODEL_SHA256  $MODEL" | sha256sum --check --status || {
  echo "The Whisper model checksum did not match; remove $MODEL and run setup again." >&2
  exit 1
}

echo
echo "Local Whisper is ready. Test it with:"
echo "  cargo run -- --voice --voice-engine whisper"
