#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TTS_MANIFEST="$ROOT/tools/windows-tts/Cargo.toml"
WINDOWS_TARGET="$ROOT/.voice-dev/windows-tts-target"
WINDOWS_CARGO="${VOICE_DEV_WINDOWS_CARGO:-}"

SHERPA_VERSION="v1.13.4"
SHERPA_ARCHIVE="sherpa-onnx-v1.13.4-win-x64-shared-MT-Release.tar.bz2"
SHERPA_URL="https://github.com/k2-fsa/sherpa-onnx/releases/download/$SHERPA_VERSION/$SHERPA_ARCHIVE"
SHERPA_SHA256="c312b30e55258d291067537ce4a6f90e155f1c16b6a10381a5729924e98b7879"
SHERPA_DIRECTORY="sherpa-onnx-v1.13.4-win-x64-shared-MT-Release"

V1_1_ARCHIVE="kokoro-int8-multi-lang-v1_1.tar.bz2"
V1_1_SHA256="a1e94694776049035c4f2c6529f003aaece993c76aae9a78995831c3c4dcafc6"
V1_1_DIRECTORY="kokoro-int8-multi-lang-v1_1"
V1_1_MODEL_FILE="model.int8.onnx"

V1_0_ARCHIVE="kokoro-multi-lang-v1_0.tar.bz2"
V1_0_SHA256="c133d26353d776da730870dac7da07dbfc9a5e3bc80cc5e8e83ab6e823be7046"
V1_0_DIRECTORY="kokoro-multi-lang-v1_0"
V1_0_MODEL_FILE="model.onnx"

INSTALL_V1_0=false
for argument in "$@"; do
  case "$argument" in
    --with-v1-0) INSTALL_V1_0=true ;;
    --help|-h)
      echo "Usage: scripts/setup-kokoro.sh [--with-v1-0]"
      echo "  --with-v1-0  Also install the larger 53-voice model."
      exit 0
      ;;
    *)
      echo "Unknown option: $argument" >&2
      exit 1
      ;;
  esac
done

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
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

mkdir -p "$KOKORO/bin" "$KOKORO/lib" "$DOWNLOADS" "$WINDOWS_TARGET"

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

install_model() {
  local archive="$1"
  local checksum="$2"
  local directory="$3"
  local model_file="$4"
  local description="$5"
  local destination="$DOWNLOADS/$archive"
  local url="https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/$archive"

  if [[ ! -f "$KOKORO/$directory/$model_file" ]]; then
    download "$url" "$destination" "$description"
    verify "$checksum" "$destination"
    echo "Installing $directory..."
    tar -xjf "$destination" -C "$KOKORO"
    rm -f "$destination"
  fi
}

if [[ ! -x "$KOKORO/bin/sherpa-onnx-offline-tts.exe" || ! -f "$KOKORO/lib/sherpa-onnx-c-api.lib" ]]; then
  download "$SHERPA_URL" "$SHERPA_DOWNLOAD" "sherpa-onnx $SHERPA_VERSION (24 MB)"
  verify "$SHERPA_SHA256" "$SHERPA_DOWNLOAD"
  echo "Installing the sherpa-onnx Windows TTS runtime..."
  tar -xjf "$SHERPA_DOWNLOAD" -C "$WORK"
  cp -a "$WORK/$SHERPA_DIRECTORY/bin/." "$KOKORO/bin/"
  cp -a "$WORK/$SHERPA_DIRECTORY/lib/." "$KOKORO/lib/"
  cp "$KOKORO/lib/sherpa-onnx-c-api.dll" "$KOKORO/bin/"
  chmod +x "$KOKORO/bin/"*.exe
  rm -f "$SHERPA_DOWNLOAD"
fi

if [[ -z "$WINDOWS_CARGO" ]]; then
  for candidate in /mnt/c/Users/*/.cargo/bin/cargo.exe; do
    if [[ -x "$candidate" ]]; then
      WINDOWS_CARGO="$candidate"
      break
    fi
  done
fi
if [[ -z "$WINDOWS_CARGO" || ! -x "$WINDOWS_CARGO" ]]; then
  echo "A Windows Rust toolchain is required to build the streaming TTS helper." >&2
  echo "Set VOICE_DEV_WINDOWS_CARGO to the WSL path of cargo.exe." >&2
  exit 1
fi

echo "Building the persistent Windows Kokoro streaming helper..."
TTS_MANIFEST_WIN="$(wslpath -w "$TTS_MANIFEST")"
WINDOWS_TARGET_WIN="$(wslpath -w "$WINDOWS_TARGET")"
WSLENV="${WSLENV:+$WSLENV:}SHERPA_ONNX_LIB_DIR/p" \
  SHERPA_ONNX_LIB_DIR="$KOKORO/lib" \
  "$WINDOWS_CARGO" build --release \
  --manifest-path "$TTS_MANIFEST_WIN" \
  --target-dir "$WINDOWS_TARGET_WIN"
cp "$WINDOWS_TARGET/release/voice-dev-tts.exe" "$KOKORO/bin/voice-dev-tts.exe"
chmod +x "$KOKORO/bin/voice-dev-tts.exe"

install_model \
  "$V1_1_ARCHIVE" "$V1_1_SHA256" "$V1_1_DIRECTORY" "$V1_1_MODEL_FILE" \
  "the lightweight quantized Kokoro v1_1 model (147 MB)"

if [[ "$INSTALL_V1_0" == true ]]; then
  install_model \
    "$V1_0_ARCHIVE" "$V1_0_SHA256" "$V1_0_DIRECTORY" "$V1_0_MODEL_FILE" \
    "the optional 53-voice Kokoro v1_0 model (349 MB)"
fi

required=(
  "$KOKORO/bin/sherpa-onnx-offline-tts.exe"
  "$KOKORO/bin/voice-dev-tts.exe"
  "$KOKORO/bin/sherpa-onnx-c-api.dll"
  "$KOKORO/$V1_1_DIRECTORY/$V1_1_MODEL_FILE"
  "$KOKORO/$V1_1_DIRECTORY/voices.bin"
  "$KOKORO/$V1_1_DIRECTORY/tokens.txt"
  "$KOKORO/$V1_1_DIRECTORY/espeak-ng-data"
  "$KOKORO/$V1_1_DIRECTORY/lexicon-us-en.txt"
  "$KOKORO/$V1_1_DIRECTORY/lexicon-zh.txt"
)
if [[ "$INSTALL_V1_0" == true ]]; then
  required+=(
    "$KOKORO/$V1_0_DIRECTORY/$V1_0_MODEL_FILE"
    "$KOKORO/$V1_0_DIRECTORY/voices.bin"
    "$KOKORO/$V1_0_DIRECTORY/tokens.txt"
    "$KOKORO/$V1_0_DIRECTORY/espeak-ng-data"
    "$KOKORO/$V1_0_DIRECTORY/lexicon-us-en.txt"
    "$KOKORO/$V1_0_DIRECTORY/lexicon-zh.txt"
  )
fi
for path in "${required[@]}"; do
  if [[ ! -e "$path" ]]; then
    echo "Kokoro installation is incomplete; expected $path" >&2
    exit 1
  fi
done

echo
echo "Local streaming Kokoro speech is ready. It will now be selected automatically."
echo "Test it with:"
echo "  cargo run -- --voice-doctor"
echo "Or require it explicitly with:"
echo "  cargo run -- --voice --tts-engine kokoro --kokoro-voice af_maple"
if [[ "$INSTALL_V1_0" == true ]]; then
  echo "The optional v1_0 voices are also ready:"
  echo "  cargo run -- --voice --kokoro-model v1_0 --kokoro-voice bf_emma"
  echo "  cargo run -- --voice --kokoro-model v1_0 --kokoro-voice bf_isabella"
else
  echo "Install the optional 53-voice model with:"
  echo "  scripts/setup-kokoro.sh --with-v1-0"
fi
