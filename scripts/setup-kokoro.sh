#!/usr/bin/env bash
set -euo pipefail

SHERPA_VERSION="v1.13.4"
SHERPA_ARCHIVE="sherpa-onnx-v1.13.4-win-x64-shared-MT-Release.tar.bz2"
SHERPA_URL="https://github.com/k2-fsa/sherpa-onnx/releases/download/$SHERPA_VERSION/$SHERPA_ARCHIVE"
SHERPA_SHA256="c312b30e55258d291067537ce4a6f90e155f1c16b6a10381a5729924e98b7879"
SHERPA_DIRECTORY="sherpa-onnx-v1.13.4-win-x64-shared-MT-Release"

MODEL_ARCHIVE="kokoro-int8-multi-lang-v1_1.tar.bz2"
MODEL_URL="https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/$MODEL_ARCHIVE"
MODEL_SHA256="a1e94694776049035c4f2c6529f003aaece993c76aae9a78995831c3c4dcafc6"
MODEL_DIRECTORY="kokoro-int8-multi-lang-v1_1"
MODEL_FILE="model.int8.onnx"

if [[ -z "${WSL_INTEROP:-}" ]]; then
  echo "This setup currently targets WSL with Windows interoperability." >&2
  exit 1
fi

WINDOWS_RUNTIME="$(powershell.exe -NoProfile -NonInteractive -Command \
  "[Console]::Out.Write(\$env:LOCALAPPDATA + '\voice-dev')" | tr -d '\r')"
RUNTIME="$(wslpath -u "$WINDOWS_RUNTIME")"
KOKORO="$RUNTIME/kokoro"
DOWNLOADS="$RUNTIME/downloads"
SHERPA_DOWNLOAD="$DOWNLOADS/$SHERPA_ARCHIVE"
MODEL_DOWNLOAD="$DOWNLOADS/$MODEL_ARCHIVE"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

mkdir -p "$KOKORO/bin" "$DOWNLOADS"

download() {
  local url="$1"
  local destination="$2"
  local description="$3"
  if [[ ! -f "$destination" ]]; then
    : > "$destination"
  fi
  echo "Downloading $description..."
  curl --fail --location --retry 3 --continue-at - --progress-bar \
    "$url" --output "$destination"
}

verify() {
  local checksum="$1"
  local file="$2"
  echo "$checksum  $file" | sha256sum --check --status || {
    echo "Checksum verification failed for $file; remove it and run setup again." >&2
    exit 1
  }
}

if [[ ! -x "$KOKORO/bin/sherpa-onnx-offline-tts.exe" ]]; then
  download "$SHERPA_URL" "$SHERPA_DOWNLOAD" "sherpa-onnx $SHERPA_VERSION (24 MB)"
  verify "$SHERPA_SHA256" "$SHERPA_DOWNLOAD"
  echo "Installing the sherpa-onnx Windows TTS runtime..."
  tar -xjf "$SHERPA_DOWNLOAD" -C "$WORK"
  cp -a "$WORK/$SHERPA_DIRECTORY/bin/." "$KOKORO/bin/"
  chmod +x "$KOKORO/bin/"*.exe
  rm -f "$SHERPA_DOWNLOAD"
fi

if [[ ! -f "$KOKORO/$MODEL_DIRECTORY/$MODEL_FILE" ]]; then
  download "$MODEL_URL" "$MODEL_DOWNLOAD" "the quantized Kokoro model (147 MB)"
  verify "$MODEL_SHA256" "$MODEL_DOWNLOAD"
  echo "Installing the Kokoro model..."
  tar -xjf "$MODEL_DOWNLOAD" -C "$KOKORO"
  rm -f "$MODEL_DOWNLOAD"
fi

required=(
  "$KOKORO/bin/sherpa-onnx-offline-tts.exe"
  "$KOKORO/$MODEL_DIRECTORY/$MODEL_FILE"
  "$KOKORO/$MODEL_DIRECTORY/voices.bin"
  "$KOKORO/$MODEL_DIRECTORY/tokens.txt"
  "$KOKORO/$MODEL_DIRECTORY/espeak-ng-data"
  "$KOKORO/$MODEL_DIRECTORY/lexicon-us-en.txt"
  "$KOKORO/$MODEL_DIRECTORY/lexicon-zh.txt"
)
for path in "${required[@]}"; do
  if [[ ! -e "$path" ]]; then
    echo "Kokoro installation is incomplete; expected $path" >&2
    exit 1
  fi
done

echo
echo "Local Kokoro speech is ready. It will now be selected automatically."
echo "Test it with:"
echo "  cargo run -- --voice-doctor"
echo "Or require it explicitly with:"
echo "  cargo run -- --voice --tts-engine kokoro --kokoro-voice af_maple"
