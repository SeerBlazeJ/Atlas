# Atlas reminders, notifications, TTS and STT setup

This note describes the reminder and voice features as implemented in this tree. Model files are not bundled in the source ZIP.

## Reminders and notifications

- Reminders are stored in SurrealDB's `reminders` table and owned by the authenticated `users` record.
- The user can create, search, edit and delete reminders from **Reminders** in the left sidebar.
- The local Ollama agent exposes `manage_reminders` (`create`, `list`, `search`, `update`, `delete`). Agent operations are scoped to the current user's account; the `manage_reminders` registry entry also participates in administrator tool permissions.
- Reminder text is embedded through the existing local Ollama `nomic-embed-text` embedding model and stored in the existing SurrealDB RAG vector-store table (`documents`, retained as the permitted table-name exception). The active reminder row is authoritative; old vector entries are filtered against active reminders when searching.
- The Rust scheduler checks every 15 seconds while Atlas is running. It processes pending reminders for currently signed-in normal-user sessions, invokes the Tauri notification plugin, and emits an in-app toast event as a fallback if OS notifications are denied.
- One-time reminders move to `notified`; recurring reminders advance to the next occurrence. Supported recurrence values are `daily`, `weekly`, `monthly`, `yearly`, and `every N minutes/hours/days/weeks/months`.
- The scheduler is in-process: notifications are not guaranteed after the Atlas process exits or before a user signs in. Launch Atlas and sign in for due reminders to be processed. A future OS service/background-daemon integration would be needed for delivery while Atlas is fully closed.

### Notification dependency

The source already declares both `tauri-plugin-notification = "2"` in `src-tauri/Cargo.toml` and `@tauri-apps/plugin-notification` in `package.json`, initializes the Rust plugin, and grants `notification:default` to the main window.

From the repository root, install frontend dependencies:

```bash
npm install
```

Then compile/check the Rust side from `src-tauri` (requires a Rust toolchain compatible with Tauri Notification Plugin v2; current upstream docs state Rust 1.90 or newer):

```bash
cd src-tauri
cargo check
```

Run in development from the repository root:

```bash
npm run tauri dev
```

The app asks for notification permission when an authenticated workspace opens. If denied, the scheduler still emits an in-app reminder toast. On Windows, upstream Tauri documentation notes native notifications are supported for installed applications; development-mode notifications may show the PowerShell identity instead of the Atlas app identity.

## Speech-to-text (STT)

The microphone button captures mono audio in the webview and sends PCM samples to the Rust voice module. The current default is **offline final transcription after pressing Stop**. Live partial transcription is only emitted if an online Sherpa recognizer is explicitly configured; `init_state()` currently leaves that recognizer unset.

The code looks for this model directory:

```text
sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8/
  encoder.int8.onnx
  decoder.int8.onnx
  joiner.int8.onnx
  tokens.txt
```

Download the [`csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8` model folder](https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8) from Hugging Face. With the Hugging Face CLI installed, a complete download can be made with:

```bash
hf download csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8 \
  --local-dir "$HOME/AI/models/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8"
```

The default folder name can sit beside the executable or under the current working directory; the most reliable approach is to set `ATLAS_STT_MODEL_DIR` to the absolute path.

Example (adjust this path to your actual model folder):

```bash
export ATLAS_STT_MODEL_DIR="$HOME/AI/models/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8"
```

STT expects 16 kHz mono audio; the code resamples captured audio to 16 kHz before decoding. Press the microphone icon, speak, then press Stop. The transcript is inserted into the composer. Enable **Auto-send voice transcription** in Settings to send it automatically after transcription.

## Text-to-speech (TTS)

TTS uses Sherpa ONNX Pocket TTS and a local reference voice WAV. Place the model folder at:

```text
sherpa-onnx-pocket-tts-int8-2026-01-26/
  encoder.onnx
  decoder.int8.onnx
  lm_flow.int8.onnx
  lm_main.int8.onnx
  text_conditioner.onnx
  vocab.json
  token_scores.json
  test_wavs/bria.wav
```

The folder is expected to contain the exact files above; in particular, `test_wavs/bria.wav` is loaded as the reference audio. The upstream [Sherpa ONNX Pocket TTS documentation](https://k2-fsa.github.io/sherpa/onnx/tts/pocket.html) provides the model archive and extraction instructions. On Linux, download and extract the same model version this code expects:

```bash
mkdir -p "$HOME/AI/models"
cd "$HOME/AI/models"
wget https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/sherpa-onnx-pocket-tts-int8-2026-01-26.tar.bz2
tar xf sherpa-onnx-pocket-tts-int8-2026-01-26.tar.bz2
rm sherpa-onnx-pocket-tts-int8-2026-01-26.tar.bz2
```

Set the absolute folder path:

```bash
export ATLAS_TTS_MODEL_DIR="$HOME/AI/models/sherpa-onnx-pocket-tts-int8-2026-01-26"
```

Open Atlas **Settings → Chat preferences → Speak responses**. It is on by default, but the preference is stored per user. TTS runs locally and requires a working audio output device. If the output device cannot be opened, or model files are missing, the Rust log reports the reason and text chat continues without speech.

## Start Atlas with both models configured

For a development session in a Bash-compatible shell:

```bash
export ATLAS_STT_MODEL_DIR="$HOME/AI/models/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8"
export ATLAS_TTS_MODEL_DIR="$HOME/AI/models/sherpa-onnx-pocket-tts-int8-2026-01-26"
npm run tauri dev
```

Also ensure Ollama is running and the RAG embedding model is installed:

```bash
ollama pull nomic-embed-text
```

For agent-managed reminders, select a local Ollama model with tool/function-call support. The OpenRouter streaming provider currently does not use the same Rig multi-turn tool-call loop, so the `manage_reminders` agent tool is available on the local Ollama path; users can still manage reminders from the UI regardless of selected chat provider.

## Screenshot layout alignment

The login/signup, chat shell, voice-denied feedback, model selector, settings drawer, dark palette and light appearance are styled to follow the report's Figures 8–15 (PDF pages 32–35). The existing chat-scoped research panel is retained as a previously requested Atlas feature, so the final workspace includes that additional right-hand panel beyond the documentation screenshots.
