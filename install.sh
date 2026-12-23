#!/bin/sh
# =============================================================================
# Atlas — end-user installer (v1.0)
#
# Standard one-liner:
#   curl -fsSL https://raw.githubusercontent.com/SeerBlazeJ/Atlas/main/install.sh | sh
#
# Or from a checkout:
#   sh install.sh
#
# This script is for people who just want the app. It downloads the latest
# published Atlas package (.deb / .rpm / .AppImage) from the GitHub releases,
# installs it, then sets up the local Ollama models and (optionally) the local
# speech models so the app is ready to use.
#
# For a development checkout instead, use install-dev.sh.
# =============================================================================

set -eu

PATH="$HOME/.local/bin:$PATH"
export PATH

# -----------------------------------------------------------------------------
# CONFIG (override via environment or flags)
# -----------------------------------------------------------------------------
ATLAS_REPO_SLUG="${ATLAS_REPO_SLUG:-SeerBlazeJ/Atlas}"     # GitHub owner/repo for releases
ATLAS_VERSION="${ATLAS_VERSION:-latest}"                   # "latest" or a tag like v1.0.0

# Recommended Ollama models (shown/used as the default).
#   nomic-embed-text — required for semantic long-term memory
#   qwen3.5:4b       — recommended primary chat / tool-calling model
ATLAS_RECOMMENDED_MODELS="${ATLAS_RECOMMENDED_MODELS:-nomic-embed-text qwen3.5:4b}"

ATLAS_NO_OLLAMA="${ATLAS_NO_OLLAMA:-0}"     # 1 = skip Ollama model pull
ATLAS_DOWNLOAD_VOICE="${ATLAS_DOWNLOAD_VOICE:-1}"  # 1 = set up STT + TTS models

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
/_/   \_\   |_|   | |___  /_/   \_\ |____/    installer (v1.0)

BANNER
}

# -----------------------------------------------------------------------------
# Argument parsing
# -----------------------------------------------------------------------------
while [ $# -gt 0 ]; do
  case "$1" in
    --no-ollama) ATLAS_NO_OLLAMA=1 ;;
    --no-voice)  ATLAS_DOWNLOAD_VOICE=0 ;;
    --models)    shift; ATLAS_RECOMMENDED_MODELS="${1:-}" ;;
    --models=*)  ATLAS_RECOMMENDED_MODELS="${1#*=}" ;;
    --version)   shift; ATLAS_VERSION="${1:-latest}" ;;
    --version=*) ATLAS_VERSION="${1#*=}" ;;
    -h|--help)
      cat <<EOF
Atlas installer (v1.0)

Usage: install.sh [options]

Options:
  --models "A B C"   Ollama models to pull (default: $ATLAS_RECOMMENDED_MODELS)
  --no-ollama        Do not pull any Ollama models
  --no-voice         Do not download the local speech (STT/TTS) models
  --version TAG      Install a specific release tag (default: latest)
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
  Linux) : ;;
  *) die "unsupported operating system: $OS (packages are published for Linux only)" ;;
esac

DISTRO="$(detect_distro)"
ARCH="$(uname -m)"
case "$ARCH" in
  x86_64|amd64) ARCH_TOKEN="amd64" ;;
  aarch64|arm64) ARCH_TOKEN="aarch64" ;;
  *) ARCH_TOKEN="$ARCH" ;;
esac

# -----------------------------------------------------------------------------
# Helpers
# -----------------------------------------------------------------------------
fetch_file() {   # $1 = url, $2 = output path
  if have curl; then
    curl -fL --retry 3 -o "$2" "$1"
  elif have wget; then
    wget -O "$2" "$1"
  else
    die "neither curl nor wget is available"
  fi
}

fetch_stdout() { # $1 = url
  if have curl; then
    curl -fsSL --retry 3 "$1"
  elif have wget; then
    wget -qO- "$1"
  else
    die "neither curl nor wget is available"
  fi
}

# -----------------------------------------------------------------------------
# Locate the release asset for this platform
# -----------------------------------------------------------------------------
RELEASE_API="https://api.github.com/repos/${ATLAS_REPO_SLUG}/releases/latest"
if [ "$ATLAS_VERSION" != "latest" ]; then
  RELEASE_API="https://api.github.com/repos/${ATLAS_REPO_SLUG}/releases/tags/${ATLAS_VERSION}"
fi

pick_asset_url() {
  # $1 = asset extension filter (e.g. ".deb", ".rpm", ".AppImage")
  ext="$1"
  printf '%s' "$RELEASE_JSON" \
    | grep -o '"browser_download_url":[[:space:]]*"[^"]*'"$ext"'"' \
    | sed 's/.*"\(https[^"]*\)"/\1/' \
    | grep -i "$ARCH_TOKEN" \
    | head -n 1
}

# -----------------------------------------------------------------------------
# Install the package for this distro
# -----------------------------------------------------------------------------
install_package() {
  info "Resolving latest Atlas release for $DISTRO ($ARCH_TOKEN)"
  RELEASE_JSON="$(fetch_stdout "$RELEASE_API")" || die "could not reach GitHub releases API"
  [ -n "$RELEASE_JSON" ] || die "empty response from GitHub releases API"

  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' EXIT INT TERM

  case "$DISTRO" in
    debian|ubuntu|linuxmint|pop|raspbian|kali|"debian"*|"ubuntu"*)
      asset_url="$(pick_asset_url ".deb")"
      [ -n "$asset_url" ] || die "no .deb asset found for $ARCH_TOKEN (is a release published?)"
      deb="$tmp/atlas.deb"
      info "Downloading $(basename "$asset_url")"
      fetch_file "$asset_url" "$deb"
      info "Installing .deb package"
      if [ -n "$SUDO" ] || [ "$(id -u)" -eq 0 ]; then
        if have apt-get; then
          $SUDO apt-get install -y "$deb" || { $SUDO dpkg -i "$deb" && $SUDO apt-get -f install -y; }
        else
          $SUDO dpkg -i "$deb"
        fi
      else
        die "sudo/root required to install the .deb package"
      fi
      ;;

    fedora|rhel|centos|rocky|almalinux|opensuse*|suse|"fedora"*|"rhel"*)
      asset_url="$(pick_asset_url ".rpm")"
      [ -n "$asset_url" ] || die "no .rpm asset found for $ARCH_TOKEN (is a release published?)"
      rpm="$tmp/atlas.rpm"
      info "Downloading $(basename "$asset_url")"
      fetch_file "$asset_url" "$rpm"
      info "Installing .rpm package"
      if [ -n "$SUDO" ] || [ "$(id -u)" -eq 0 ]; then
        if have dnf; then
          $SUDO dnf install -y "$rpm"
        elif have zypper; then
          $SUDO zypper --non-interactive install --allow-unsigned-rpm "$rpm"
        else
          $SUDO rpm -Uvh --replacepkgs "$rpm"
        fi
      else
        die "sudo/root required to install the .rpm package"
      fi
      ;;

    *)
      asset_url="$(pick_asset_url ".AppImage")"
      [ -n "$asset_url" ] || die "no .AppImage asset found for $ARCH_TOKEN (is a release published?)"
      info "Installing AppImage (no system package manager for '$DISTRO')"
      bin_dir="$HOME/.local/bin"
      app_dir="$HOME/.local/share/atlas"
      mkdir -p "$bin_dir" "$app_dir"
      appimage="$app_dir/Atlas.AppImage"
      fetch_file "$asset_url" "$appimage"
      chmod +x "$appimage"
      ln -sf "$appimage" "$bin_dir/atlas"
      write_desktop_entry "$appimage"
      log "installed: $appimage"
      log "launcher:  $bin_dir/atlas (ensure $bin_dir is on your PATH)"
      ;;
  esac
}

write_desktop_entry() {
  # $1 = absolute path to AppImage
  apps="$HOME/.local/share/applications"
  mkdir -p "$apps"
  cat > "$apps/atlas.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Atlas
Comment=Offline-first desktop AI assistant
Exec=$1
Terminal=false
Categories=Utility;
StartupWMClass=Atlas
EOF
  log "created desktop entry: $apps/atlas.desktop"
}

# -----------------------------------------------------------------------------
# Environment for the installed app
# -----------------------------------------------------------------------------
write_app_env() {
  # The app reads OLLAMA_HOST and the voice model dirs from the environment.
  # environment.d is honoured by the systemd user session (desktop launches);
  # we also append to ~/.profile for non-systemd logins.
  env_dir="$HOME/.config/environment.d"
  mkdir -p "$env_dir"
  env_file="$env_dir/atlas.conf"
  touch "$env_file"
  set_env_kv() { # $1 = key, $2 = value
    grep -v -E "^[[:space:]]*$1=" "$env_file" > "$env_file.tmp" 2>/dev/null || true
    printf '%s=%s\n' "$1" "$2" >> "$env_file.tmp"
    mv "$env_file.tmp" "$env_file"
  }
  set_env_kv OLLAMA_HOST "http://127.0.0.1:11434"
  [ -n "${STT_DIR:-}" ] && set_env_kv ATLAS_STT_MODEL_DIR "$STT_DIR"
  [ -n "${TTS_DIR:-}" ] && set_env_kv ATLAS_TTS_MODEL_DIR "$TTS_DIR"
  log "wrote app environment: $env_file"
}

# -----------------------------------------------------------------------------
# Ollama models
# -----------------------------------------------------------------------------
pull_ollama_models() {
  if [ "$ATLAS_NO_OLLAMA" = "1" ]; then
    log "skipping Ollama models (--no-ollama)"
    return 0
  fi
  if ! have ollama; then
    warn "Ollama not found — install it from https://ollama.com, then run:"
    warn "  ollama pull $ATLAS_RECOMMENDED_MODELS"
    return 0
  fi
  info "Pulling Ollama models (recommended set)"
  log "recommended: $ATLAS_RECOMMENDED_MODELS"
  for model in $ATLAS_RECOMMENDED_MODELS; do
    [ -n "$model" ] || continue
    log "ollama pull $model"
    ollama pull "$model" || warn "failed to pull '$model' (is 'ollama serve' running?)"
  done
}

# -----------------------------------------------------------------------------
# Voice models (STT + TTS)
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

download_voice_models() {
  if [ "$ATLAS_DOWNLOAD_VOICE" != "1" ]; then
    log "skipping speech models (--no-voice)"
    return 0
  fi
  info "Setting up local speech models (STT + TTS)"

  models_dir="$HOME/AI/models"
  mkdir -p "$models_dir"
  STT_DIR="$models_dir/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8"
  TTS_DIR="$models_dir/sherpa-onnx-pocket-tts-int8-2026-01-26"

  # Speech-to-text: NVIDIA Parakeet via Hugging Face.
  if [ -d "$STT_DIR" ] && [ -n "$(ls -A "$STT_DIR" 2>/dev/null)" ]; then
    log "STT model already present at $STT_DIR"
  elif ensure_hf_cli; then
    hf_bin="$(command -v hf || command -v huggingface-cli)"
    log "Downloading STT model (~641 MB) into $STT_DIR"
    "$hf_bin" download csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8 \
      --local-dir "$STT_DIR" || warn "STT model download failed"
  else
    warn "Hugging Face CLI unavailable; install it and run:"
    warn "  hf download csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8 --local-dir \"$STT_DIR\""
  fi

  # Text-to-speech: Pocket TTS release tarball.
  if [ -d "$TTS_DIR" ] && [ -n "$(ls -A "$TTS_DIR" 2>/dev/null)" ]; then
    log "TTS model already present at $TTS_DIR"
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
}

# -----------------------------------------------------------------------------
# Summary
# -----------------------------------------------------------------------------
print_summary() {
  printf '\n'
  info "Atlas v1.0 is installed"
  printf '\n'
  printf '  Next steps\n'
  printf '  ----------\n'
  printf '  1. Start Ollama if it is not already running:   ollama serve\n'
  printf '  2. Launch Atlas from your application menu, or run:  atlas\n'
  printf '  3. Open Settings in-app to sign in / create the administrator account.\n'
  printf '\n'
  printf '  Recommended Ollama models: %s\n' "$ATLAS_RECOMMENDED_MODELS"
  printf '  Speech models (if downloaded) live under ~/AI/models; their paths were\n'
  printf '  written to ~/.config/environment.d/atlas.conf for desktop launches.\n'
  printf '\n'
}

# -----------------------------------------------------------------------------
# Main
# -----------------------------------------------------------------------------
main() {
  banner
  info "Detected platform: $OS ($DISTRO, $ARCH_TOKEN)"
  install_package
  download_voice_models
  write_app_env
  pull_ollama_models
  print_summary
}

main "$@"
