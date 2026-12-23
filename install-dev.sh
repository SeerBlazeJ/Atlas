#!/bin/sh
# =============================================================================
# Atlas — development setup (v1.0)
#
#   sh install-dev.sh
#
# Clones (or updates) the Atlas source repository, installs the Tauri system
# prerequisites, the frontend (npm) and Python document dependencies, writes a
# starter .env, then lets you choose which Ollama models to pull and whether to
# download the local speech (STT/TTS) models — our current models are shown and
# offered as the recommended default. Finally it can launch `npm run tauri dev`.
#
# For installing the packaged app instead, use install.sh.
# =============================================================================

set -eu

PATH="$HOME/.local/bin:$PATH"
export PATH

# -----------------------------------------------------------------------------
# CONFIG (override via environment)
# -----------------------------------------------------------------------------
ATLAS_REPO="${ATLAS_REPO:-https://github.com/SeerBlazeJ/Atlas.git}"
ATLAS_BRANCH="${ATLAS_BRANCH:-main}"
ATLAS_DIR="${ATLAS_DIR:-$HOME/Atlas}"

# Our current, recommended Ollama models (offered as the default).
ATLAS_RECOMMENDED_MODELS="nomic-embed-text qwen3.5:4b"

# Python packages.
ATLAS_PY_DEPS="${ATLAS_PY_DEPS:-python-docx reportlab python-pptx pypdf}"
ATLAS_PY_OPTIONAL="${ATLAS_PY_OPTIONAL:-matplotlib fpdf2 pandas openpyxl}"

# Opt-in switches (set to 1 to enable).
ATLAS_INSTALL_SYSTEM_DEPS="${ATLAS_INSTALL_SYSTEM_DEPS:-0}"
ATLAS_INSTALL_RUST="${ATLAS_INSTALL_RUST:-0}"
ATLAS_INSTALL_OPTIONAL_PY="${ATLAS_INSTALL_OPTIONAL_PY:-0}"
ATLAS_RUN="${ATLAS_RUN:-0}"

# -----------------------------------------------------------------------------
# Output helpers
# -----------------------------------------------------------------------------
info()  { printf '\033[1;36m==>\033[0m %s\n' "$*"; }
log()   { printf '    %s\n' "$*"; }
warn()  { printf '\033[1;33mwarning:\033[0m %s\n' "$*" >&2; }
die()   { printf '\033[1;31merror:\033[0m %s\n' "$*" >&2; exit 1; }
have()  { command -v "$1" >/dev/null 2>&1; }

banner() {
  cat <<'BANNER'

    _      _____   _          _      ____
   / \    |_   _| | |        / \    / ___|
  / _ \     | |   | |       / _ \   \___ \
 / ___ \    | |   | |      / ___ \   ___) |
/_/   \_\   |_|   | |___  /_/   \_\ |____/    dev setup (v1.0)

BANNER
}

# -----------------------------------------------------------------------------
# Argument parsing
# -----------------------------------------------------------------------------
while [ $# -gt 0 ]; do
  case "$1" in
    --models)    shift; ATLAS_MODELS="${1:-}" ;;
    --models=*)  ATLAS_MODELS="${1#*=}" ;;
    --no-voice)  ATLAS_NO_VOICE=1 ;;
    --no-ollama) ATLAS_NO_OLLAMA=1 ;;
    --run)       ATLAS_RUN=1 ;;
    -h|--help)
      cat <<EOF
Atlas development setup (v1.0)

Usage: install-dev.sh [options]

Options:
  --models "A B C"   Ollama models to pull (recommended: $ATLAS_RECOMMENDED_MODELS)
  --no-ollama        Do not pull any Ollama models
  --no-voice         Do not download the local speech (STT/TTS) models
  --run              Launch 'npm run tauri dev' when setup finishes
  -h, --help         Show this help
EOF
      exit 0 ;;
    *) warn "ignoring unknown argument: $1" ;;
  esac
  shift
done

# -----------------------------------------------------------------------------
# Platform detection
# -----------------------------------------------------------------------------
SUDO=""
if [ "$(id -u)" -ne 0 ]; then
  if have sudo; then SUDO="sudo"; fi
fi

detect_distro() {
  if [ -r /etc/os-release ]; then
    # shellcheck disable=SC1091
    . /etc/os-release
    printf '%s' "${ID:-${ID_LIKE:-unknown}}"
  else
    printf 'unknown'
  fi
}

OS="$(uname -s)"
case "$OS" in
  Linux|Darwin) : ;;
  *) die "unsupported operating system: $OS (Atlas targets Linux and macOS)" ;;
esac

DISTRO="$(detect_distro)"

# -----------------------------------------------------------------------------
# Interactive prompt helpers
# -----------------------------------------------------------------------------
# Prompts only when attached to a terminal; otherwise returns the default.
prompt_yes_no() { # $1 = question, $2 = default (y/n)
  q="$1"; def="$2"
  if [ -t 0 ]; then
    printf '%s [%s]: ' "$q" "$([ "$def" = y ] && echo 'Y/n' || echo 'y/N')"
    read -r reply || reply=""
    [ -z "$reply" ] && reply="$def"
    case "$reply" in [Yy]*) return 0 ;; *) return 1 ;; esac
  fi
  [ "$def" = y ]
}

# -----------------------------------------------------------------------------
# System prerequisites
# -----------------------------------------------------------------------------
install_system_deps() {
  info "Installing Tauri v2 system dependencies"
  if [ "$(id -u)" -ne 0 ] && [ -z "$SUDO" ]; then
    warn "sudo not available — cannot install system packages automatically"
    return 0
  fi
  case "$DISTRO" in
    debian|ubuntu|linuxmint|pop|raspbian|"debian"*|"ubuntu"*)
      $SUDO apt-get update
      $SUDO apt-get install -y libwebkit2gtk-4.1-dev build-essential curl wget file \
        libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev
      ;;
    fedora|rhel|centos|"fedora"*)
      $SUDO dnf install -y webkit2gtk4.1-devel openssl-devel curl wget file \
        libxdo-devel libappindicator-gtk3-devel librsvg2-devel gcc gcc-c++
      ;;
    arch|manjaro|endeavouros|"arch"*)
      $SUDO pacman -Sy --needed --noconfirm webkit2gtk-4.1 base-devel curl wget file \
        xdotool openssl libappindicator-gtk3 librsvg
      ;;
    *)
      warn "Unrecognised distro '$DISTRO' — install the Tauri v2 Linux deps manually (README §Prerequisites)"
      ;;
  esac
}

check_command() {
  # $1 = command, $2 = human name, $3 = install hint
  if have "$1"; then
    log "found $2 ($(command -v "$1"))"
    return 0
  fi
  warn "missing $2 — $3"
  return 1
}

check_prerequisites() {
  info "Checking prerequisites"
  missing=0

  check_command git "git" "install git" || missing=1 || true
  check_command node "Node.js 18+" "install Node.js from https://nodejs.org" || missing=1 || true
  check_command npm "npm" "npm ships with Node.js" || missing=1 || true
  check_command cargo "Rust/Cargo 1.90+" "run: curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh" || missing=1 || true
  check_command python3 "Python 3.10+" "install Python 3 and pip" || missing=1 || true

  if have node; then
    node_major="$(node -p 'process.versions.node.split(".")[0]' 2>/dev/null || echo 0)"
    if [ "$node_major" -lt 18 ] 2>/dev/null; then
      warn "Node.js $node_major detected; Atlas needs Node.js 18 or newer"
    fi
  fi

  if ! have ollama; then
    warn "Ollama not found — install from https://ollama.com (needed for local models)"
  fi

  if [ "$missing" -ne 0 ]; then
    if [ "$ATLAS_INSTALL_SYSTEM_DEPS" = "1" ]; then
      install_system_deps
    elif [ "$ATLAS_INSTALL_RUST" = "1" ] && ! have cargo; then
      info "Installing Rust via rustup"
      curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
      # shellcheck disable=SC1091
      [ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
    else
      warn "One or more prerequisites are missing. Re-run with ATLAS_INSTALL_SYSTEM_DEPS=1 / ATLAS_INSTALL_RUST=1"
      warn "or install them manually, then re-run this installer."
    fi
  fi

  have git || die "git is required to fetch Atlas"
  if ! have cargo; then
    info "Installing Rust via rustup (required to build the backend)"
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
    # shellcheck disable=SC1091
    [ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
  fi
  have cargo || die "cargo is required; install Rust and re-run"
}

# -----------------------------------------------------------------------------
# Fetch source
# -----------------------------------------------------------------------------
fetch_source() {
  if [ -f package.json ] && [ -f src-tauri/Cargo.toml ]; then
    ATLAS_DIR="$(pwd)"
    info "Using existing Atlas checkout at $ATLAS_DIR"
    return 0
  fi

  info "Fetching Atlas into $ATLAS_DIR"
  if [ -d "$ATLAS_DIR/.git" ]; then
    log "Updating existing checkout"
    git -C "$ATLAS_DIR" pull --ff-only
  else
    git clone --branch "$ATLAS_BRANCH" --depth 1 "$ATLAS_REPO" "$ATLAS_DIR"
  fi
  cd "$ATLAS_DIR"
  [ -f package.json ] || die "checkout at $ATLAS_DIR does not look like Atlas (no package.json)"
}

# -----------------------------------------------------------------------------
# Frontend / env / Python
# -----------------------------------------------------------------------------
install_frontend() {
  info "Installing frontend dependencies (npm install)"
  npm install
}

write_env() {
  env_file="$ATLAS_DIR/.env"
  if [ -f "$env_file" ]; then
    info "Keeping existing .env"
    return 0
  fi
  info "Writing starter .env"
  cat > "$env_file" <<'EOF'
# --- Atlas configuration (git-ignored) ---

# Local model context/turn budget
ATLAS_SLM_NUM_CTX=8192          # 2048-32768, default 8192
ATLAS_SLM_KEEP_ALIVE=2m         # how long the active local model stays loaded when idle
ATLAS_AGENT_MAX_TURNS=12        # max model calls in multi-step agent work

# Remote provider (optional)
OPENROUTER_API_KEY=             # only needed for OpenRouter models

# Voice model locations (optional; set by the dev setup if you downloaded them)
# ATLAS_STT_MODEL_DIR=/absolute/path/to/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8
# ATLAS_TTS_MODEL_DIR=/absolute/path/to/sherpa-onnx-pocket-tts-int8-2026-01-26

# Optional: let Atlas pip-install missing Python doc deps automatically
# ATLAS_AUTO_INSTALL_PYTHON_DEPS=1
EOF
  log "created $env_file"
}

install_python_deps() {
  info "Installing Python document dependencies"
  if ! have python3; then
    warn "python3 not found — skipping Python dependencies (README step 6)"
    return 0
  fi
  if ! python3 -m pip --version >/dev/null 2>&1; then
    warn "pip not available for python3 — skipping (install pip, then re-run)"
    return 0
  fi

  pkgs="$ATLAS_PY_DEPS"
  if [ "$ATLAS_INSTALL_OPTIONAL_PY" = "1" ]; then
    pkgs="$pkgs $ATLAS_PY_OPTIONAL"
  fi

  err="$(mktemp)"
  if python3 -m pip install --user $pkgs >"$err" 2>&1; then
    log "installed: $pkgs"
  elif grep -q "externally-managed-environment" "$err" 2>/dev/null; then
    warn "externally-managed Python (PEP 668) detected; retrying with --break-system-packages"
    if python3 -m pip install --user --break-system-packages $pkgs >"$err" 2>&1; then
      log "installed: $pkgs"
    else
      warn "could not install Python deps automatically. Run:"
      warn "  python3 -m pip install --user $pkgs"
    fi
  else
    warn "could not install Python deps automatically (see README step 6)"
    sed 's/^/    /' "$err" | tail -n 5 >&2 || true
  fi
  rm -f "$err"
}

# -----------------------------------------------------------------------------
# .env key updater
# -----------------------------------------------------------------------------
set_env_var() { # $1 = key, $2 = value
  env_file="$ATLAS_DIR/.env"
  [ -f "$env_file" ] || return 0
  tmp="$(mktemp)"
  grep -v -E "^[[:space:]]*#?[[:space:]]*$1=" "$env_file" > "$tmp" || true
  printf '%s=%s\n' "$1" "$2" >> "$tmp"
  mv "$tmp" "$env_file"
}

# -----------------------------------------------------------------------------
# Ollama models — choose interactively (recommended set offered by default)
# -----------------------------------------------------------------------------
choose_ollama_models() {
  [ "${ATLAS_NO_OLLAMA:-0}" = "1" ] && { log "skipping Ollama models (--no-ollama)"; return 0; }
  [ -n "${ATLAS_MODELS:-}" ] && { ATLAS_SELECTED_MODELS="$ATLAS_MODELS"; pull_selected_models; return 0; }

  info "Ollama models"
  cat <<EOF
    Our current, recommended models:
      • nomic-embed-text   (required for semantic long-term memory)
      • qwen3.5:4b         (recommended primary chat / tool-calling model)

    Options:
      1) Pull the recommended set   [$ATLAS_RECOMMENDED_MODELS]   (default)
      2) Enter a custom list
      3) Skip pulling models
EOF

  if [ ! -t 0 ]; then
    log "non-interactive shell — using the recommended set"
    ATLAS_SELECTED_MODELS="$ATLAS_RECOMMENDED_MODELS"
    pull_selected_models
    return 0
  fi

  printf '  Choose [1]: '
  read -r choice || choice=""
  case "${choice:-1}" in
    2)
      printf '  Enter space-separated model tags: '
      read -r custom || custom=""
      ATLAS_SELECTED_MODELS="$custom"
      ;;
    3)
      log "skipping Ollama models"
      return 0
      ;;
    *)
      ATLAS_SELECTED_MODELS="$ATLAS_RECOMMENDED_MODELS"
      ;;
  esac
  pull_selected_models
}

pull_selected_models() {
  if ! have ollama; then
    info "Ollama not installed — skipping model download (README step 4)"
    warn "install Ollama, then run: ollama pull $ATLAS_SELECTED_MODELS"
    return 0
  fi
  info "Pulling Ollama models"
  for model in $ATLAS_SELECTED_MODELS; do
    [ -n "$model" ] || continue
    log "ollama pull $model"
    ollama pull "$model" || warn "failed to pull '$model' (is 'ollama serve' running?)"
  done
}

# -----------------------------------------------------------------------------
# File download helper
# -----------------------------------------------------------------------------
fetch_file() { # $1 = url, $2 = output path
  if have curl; then
    curl -fL --retry 3 -o "$2" "$1"
  elif have wget; then
    wget -O "$2" "$1"
  else
    return 1
  fi
}

# -----------------------------------------------------------------------------
# Voice models (STT + TTS) — choose interactively
# -----------------------------------------------------------------------------
ensure_hf_cli() {
  have hf && return 0
  have huggingface-cli && return 0
  if have python3 && python3 -m pip --version >/dev/null 2>&1; then
    info "Installing Hugging Face CLI (huggingface_hub) for the STT model"
    python3 -m pip install --user --quiet huggingface_hub >/dev/null 2>&1 ||
      python3 -m pip install --user --break-system-packages --quiet huggingface_hub >/dev/null 2>&1 ||
      true
  fi
  have hf && return 0
  have huggingface-cli && return 0
  return 1
}

choose_voice_models() {
  [ "${ATLAS_NO_VOICE:-0}" = "1" ] && { log "skipping speech models (--no-voice)"; return 0; }
  if [ "${ATLAS_DOWNLOAD_VOICE:-}" = "0" ]; then
    log "skipping speech models"
    return 0
  fi

  info "Local speech models (optional)"
  log "STT: NVIDIA Parakeet (sherpa-onnx) — ~641 MB"
  log "TTS: Pocket TTS (sherpa-onnx)"
  if ! prompt_yes_no "  Download the local speech models now?" y; then
    log "skipping speech models (text chat works without them)"
    return 0
  fi
  download_voice_models
}

download_voice_models() {
  info "Setting up voice models (STT + TTS)"

  models_dir="$HOME/AI/models"
  mkdir -p "$models_dir"
  stt_dir="$models_dir/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8"
  tts_dir="$models_dir/sherpa-onnx-pocket-tts-int8-2026-01-26"

  # Speech-to-text: NVIDIA Parakeet via Hugging Face.
  if [ -d "$stt_dir" ] && [ -n "$(ls -A "$stt_dir" 2>/dev/null)" ]; then
    log "STT model already present at $stt_dir"
  elif ensure_hf_cli; then
    hf_bin="$(command -v hf || command -v huggingface-cli)"
    log "Downloading STT model (~641 MB) into $stt_dir"
    "$hf_bin" download csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8 \
      --local-dir "$stt_dir" || warn "STT model download failed"
  else
    warn "Hugging Face CLI ('hf') unavailable; install it and run:"
    warn "  hf download csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8 --local-dir \"$stt_dir\""
  fi

  # Text-to-speech: Pocket TTS release tarball.
  if [ -d "$tts_dir" ] && [ -n "$(ls -A "$tts_dir" 2>/dev/null)" ]; then
    log "TTS model already present at $tts_dir"
  else
    tts_tar="sherpa-onnx-pocket-tts-int8-2026-01-26.tar.bz2"
    tts_url="https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/$tts_tar"
    log "Downloading TTS model into $models_dir"
    if ( cd "$models_dir" && fetch_file "$tts_url" "$tts_tar" && tar xf "$tts_tar" ); then
      log "extracted $tts_tar"
    else
      warn "TTS model download/extract failed"
    fi
  fi

  if [ -d "$stt_dir" ]; then
    set_env_var ATLAS_STT_MODEL_DIR "$stt_dir"
    log "set ATLAS_STT_MODEL_DIR=$stt_dir"
  fi
  if [ -d "$tts_dir" ]; then
    set_env_var ATLAS_TTS_MODEL_DIR "$tts_dir"
    log "set ATLAS_TTS_MODEL_DIR=$tts_dir"
  fi
}

# -----------------------------------------------------------------------------
# Summary
# -----------------------------------------------------------------------------
print_summary() {
  printf '\n'
  info "Atlas development environment is ready at $ATLAS_DIR"
  printf '\n'
  printf '  Next steps\n'
  printf '  ----------\n'
  printf '  1. Start Ollama if it is not already running:   ollama serve\n'
  printf '  2. Review configuration:                        %s/.env\n' "$ATLAS_DIR"
  printf '  3. Run in development:                          npm run tauri dev\n'
  printf '  4. Build production packages:                   npm run tauri build\n'
  printf '\n'
  printf '  Recommended models: %s\n' "$ATLAS_RECOMMENDED_MODELS"
  printf '  Voice: STT/TTS models (if downloaded) live under ~/AI/models and their\n'
  printf '  paths were written to .env (ATLAS_STT_MODEL_DIR / ATLAS_TTS_MODEL_DIR).\n'
  printf '\n'
}

# -----------------------------------------------------------------------------
# Main
# -----------------------------------------------------------------------------
main() {
  banner
  info "Detected platform: $OS ($DISTRO)"
  check_prerequisites
  fetch_source
  install_frontend
  write_env
  install_python_deps
  choose_ollama_models
  choose_voice_models
  print_summary

  if [ "$ATLAS_RUN" = "1" ]; then
    info "Launching development server"
    exec npm run tauri dev
  fi
}

main "$@"
