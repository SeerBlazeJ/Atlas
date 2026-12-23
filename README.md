# Atlas

Atlas is an **offline-first desktop AI assistant** built with [Tauri v2](https://tauri.app), a Rust backend and a React (Vite) frontend. It runs local small language models through [Ollama](https://ollama.com) by default and can also stream from a remote OpenRouter provider. Beyond chat, Atlas bundles long-term vector memory, a research panel, deterministic rich-document generation (DOCX / PDF / PPTX), reminders, speech-to-text and text-to-speech, multi-user accounts with an admin console, and a safety-first tool-execution layer.

- Application version: **1.0**
- License: **GNU GPL v2** (see [LICENSE](file:///home/seerblazej/Projects/atlas_overhaul_phased/LICENSE))

---

## Highlights

- **Local-first chat** with streaming responses via Ollama, plus optional OpenRouter remote models.
- **Deterministic routing + multi-agent pipeline** — explicit intents are routed in Rust; ambiguous or compound requests go through a plan-guided, bounded tool loop.
- **Direct built-in tools** — standard Atlas capabilities are registered as normal agent tools; tool invocation does not depend on embeddings or semantic catalogue retrieval.
- **External MCP connections** — administrators can connect Streamable HTTP or local stdio MCP servers. Two compact dispatcher tools discover relevant external tools on demand and execute them without loading every remote schema into each prompt.
- **Long-term memory** — cross-chat facts stored in a SurrealDB-backed vector store (`rig` + `rig-surrealdb`).
- **Rich document generation** — the model emits a strict, typed document contract; a fixed Python renderer produces validated **DOCX, PDF and PPTX** files (never model-written renderer code).
- **Web research pipeline** with a dedicated right-hand sources panel.
- **Voice** — offline speech-to-text (NVIDIA Parakeet via Sherpa-ONNX) and local text-to-speech (Sherpa-ONNX Pocket TTS).
- **Reminders** with recurrence (`daily`, `weekly`, `monthly`, `yearly`, `every N minutes/hours/days/weeks/months`) and desktop notifications.
- **Accounts & admin** — first-run administrator bootstrap, Argon2 password hashing, per-user chats/tools/reminders, suspension, role-based tool defaults, per-user Allow/Deny overrides, MCP server management and audit logs. A global tool disable always takes precedence.
- **Tooling & safety** — command execution with safeguards, a firewall manager tool, and persisted per-tool access policy.

---

## Architecture

```text
React UI (Vite)  ⇄  Tauri IPC (Rust commands)
                          │
        ┌─────────────────┼──────────────────────────┐
        │                 │                          │
   Providers         Tools & Pipeline           Database
   • ollama          • router / direct          • SurrealDB (surrealkv)
   • openrouter      • pipeline (multi-agent)   • users, chats, tools,
   • settings        • document / document_builder.py
                     • command_exec, python_exec
                     • web, MCP dispatcher, memory
                     • firewall, safeguards
        │
   Voice (stt/tts, Sherpa-ONNX)   Reminders scheduler (in-process, 15s tick)
```

- **Frontend** (`src/`) — React components, hooks and constants. Chat shell, settings drawer, research panel, reminders panel, auth screen, admin dashboard and voice input are split into components under [src/components](file:///home/seerblazej/Projects/atlas_overhaul_phased/src/components).
- **Backend** (`src-tauri/src/`) — Tauri commands and modules: `providers/` (model routing, streaming, settings), `tools/` (agent tools + document renderer), `database/` (SurrealDB schema, users, chats, memory), `voice/` (STT/TTS), `reminders.rs`.
- **Prompts & schemas** — model-facing prompts live in [src-tauri/prompts](file:///home/seerblazej/Projects/atlas_overhaul_phased/src-tauri/prompts) and Tauri capability/permission schemas in [src-tauri/schemas](file:///home/seerblazej/Projects/atlas_overhaul_phased/src-tauri/schemas).

---

## Tech stack & dependencies

### Frontend

| Package | Version | Purpose |
|---|---|---|
| `react` / `react-dom` | ^18.3.1 | UI runtime |
| `vite` | ^6.0.7 | Dev server & bundler |
| `@vitejs/plugin-react` | ^4.3.4 | React fast refresh |
| `@tauri-apps/api` | ^2.12.0 | Tauri IPC from the webview |
| `@tauri-apps/cli` | ^2 | `tauri` build/dev CLI |
| `@tauri-apps/plugin-notification` | ^2 | Desktop notifications |
| `react-markdown` | ^9.1.0 | Render assistant Markdown |
| `remark-gfm` | ^4.0.1 | GFM tables, task lists, etc. |
| `react-syntax-highlighter` | ^16.1.1 | Code block highlighting |

### Backend (Rust) — from [src-tauri/Cargo.toml](file:///home/seerblazej/Projects/atlas_overhaul_phased/src-tauri/Cargo.toml)

| Crate | Version | Purpose |
|---|---|---|
| `tauri` | 2 | Desktop app framework |
| `tauri-plugin-opener` / `tauri-plugin-notification` | 2 | Open links/files, desktop notifications |
| `rig` / `rig-surrealdb` | 0.42.0 | LLM orchestration, direct tool calling, long-term memory vector store |
| `surrealdb` (`kv-surrealkv`) | 3.2.4 | Embedded database + vector store |
| `reqwest` | 0.13.4 (`json`, `stream`) | HTTP/streaming clients |
| `tokio` / `tokio-util` / `futures*` | 1 / 0.7 / 0.3 | Async runtime & streams |
| `sherpa-onnx` | 1.13.7 | On-device STT/TTS inference |
| `rodio` | 0.19 | Audio playback for TTS |
| `argon2` / `rand_core` | 0.5 / 0.6 | Password hashing & random IDs |
| `serde` / `serde_json` | 1 | (De)serialization |
| `chrono` | 0.4.45 | Timestamps & reminders |
| `walkdir` / `zip` | 2.5 / 2.4 | Filesystem walking & archive handling |
| `dotenvy` | 0.15 | Load `.env` configuration |
| `anyhow` / `thiserror` | 1 / 2 | Error handling |

### Document pipeline (Python 3)

The rich-document renderer ([document_builder.py](file:///home/seerblazej/Projects/atlas_overhaul_phased/src-tauri/src/tools/document_builder.py)) and the `execute_python` tool invoke `python3`:

- **Required for documents:** `python-docx`, `reportlab`, `python-pptx`
- **Optional (for generated Python / charts / data):** `matplotlib`, `fpdf2`, `pandas`, `openpyxl`

Atlas can optionally auto-install these on demand when `ATLAS_AUTO_INSTALL_PYTHON_DEPS=1` is set (see [Configuration](#configuration)).

### Web scraper (Java, optional)

[src-tauri/java-scraper](file:///home/seerblazej/Projects/atlas_overhaul_phased/src-tauri/java-scraper) is a standalone Maven module (Java 17) that emits JSON:

- `org.jsoup:jsoup` 1.17.2 — HTML parsing
- `com.google.code.gson:gson` 2.10.1 — JSON output

---

## Prerequisites

Install the following on your machine:

1. **Node.js 18+** and **npm**
2. **Rust** (stable, **1.90+** recommended for the Tauri notification plugin) and **Cargo**
3. **Tauri v2 system dependencies** — on Linux (Debian/Ubuntu):
   ```bash
   sudo apt install libwebkit2gtk-4.1-dev build-essential curl wget file \
     libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev
   ```
   (Fedora: `webkit2gtk4.1-devel`, `openssl-devel`, `librsvg2-devel`, etc.)
4. **[Ollama](https://ollama.com)** running locally (default `http://localhost:11434`)
5. **Python 3.10+** with `pip`
6. **Java 17 + Maven** (only if you want to rebuild the scraper)
7. A working **audio output device** (for TTS) and microphone (for STT)

---

## Installation & setup

There are two supported paths: a **one-line install** for people who just want the app, and a **scripted development setup** for people who want to run Atlas from source. The numbered steps further down describe what those scripts do, for manual/reference setup.

### A. Install the app (end users)

```bash
curl -fsSL https://raw.githubusercontent.com/SeerBlazeJ/Atlas/main/install.sh | sh
```

`install.sh` downloads the latest published package for your distribution — **`.deb`** (Debian/Ubuntu/Mint/Pop), **`.rpm`** (Fedora/RHEL/CentOS/openSUSE) or **`.AppImage`** (everything else) — installs it, then sets up the local Ollama models and (by default) the local speech models so the app is ready to use.

```text
--models "A B C"   Ollama models to pull (default: nomic-embed-text qwen3.5:4b)
--no-ollama        Do not pull any Ollama models
--no-voice         Do not download the local speech (STT/TTS) models
--version TAG      Install a specific release tag (default: latest)
```

When run from a checkout (`sh install.sh`) it works the same way.

### B. Development setup (from source)

```bash
git clone https://github.com/SeerBlazeJ/Atlas.git
cd Atlas
sh install-dev.sh
```

`install-dev.sh` clones or updates the repository, installs the Tauri system prerequisites, the npm and Python dependencies, and writes a starter `.env`. It then lets you choose:

- **Ollama models** — the recommended set (`nomic-embed-text`, `qwen3.5:4b`) is offered as the default; you can also enter a custom list or skip pulling models.
- **Speech models** — whether to download the local STT/TTS models (default yes).

Pass `--run` to launch `npm run tauri dev` when setup finishes (equivalent to `ATLAS_RUN=1`).

### 1. Clone the repository

```bash
git clone https://github.com/SeerBlazeJ/Atlas.git
cd Atlas
```

### 2. Install frontend dependencies

```bash
npm install
```

### 3. Configure environment variables

Create a `.env` file in the repository root (it is git-ignored). Minimal example:

```dotenv
# Local model context/turn budget
ATLAS_SLM_NUM_CTX=8192          # 2048–32768, default 8192
ATLAS_SLM_KEEP_ALIVE=2m         # how long the active local model stays loaded when idle
ATLAS_AGENT_MAX_TURNS=12        # max model calls in multi-step agent work

# Remote provider (optional)
OPENROUTER_API_KEY=             # only needed for OpenRouter models

# Voice model locations (see step 5)
ATLAS_STT_MODEL_DIR=/absolute/path/to/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8
ATLAS_TTS_MODEL_DIR=/absolute/path/to/sherpa-onnx-pocket-tts-int8-2026-01-26

# Optional: let Atlas pip-install missing Python doc deps automatically
# ATLAS_AUTO_INSTALL_PYTHON_DEPS=1
```

### 4. Pull the local models (Ollama)

```bash
ollama pull nomic-embed-text          # required only for semantic long-term memory
ollama pull qwen3.5:4b                # recommended primary chat / tool-calling model
# optional alternatives
ollama pull llama3.2:3b
ollama pull qwen3.5:0.8b              # optional helper for titles / fact extraction
```

The UI also lets you pick any other installed Ollama tag, or an OpenRouter model when `OPENROUTER_API_KEY` is set.

### 5. Voice models (optional)

**Speech-to-text** — download the Parakeet ONNX model folder (≈641 MB) and point `ATLAS_STT_MODEL_DIR` at it:

```bash
hf download csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8 \
  --local-dir "$HOME/AI/models/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8"
```

**Text-to-speech** — download and extract the Pocket TTS model:

```bash
mkdir -p "$HOME/AI/models" && cd "$HOME/AI/models"
wget https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/sherpa-onnx-pocket-tts-int8-2026-01-26.tar.bz2
tar xf sherpa-onnx-pocket-tts-int8-2026-01-26.tar.bz2
```

Then set `ATLAS_TTS_MODEL_DIR` to the extracted folder. These model directories are **git-ignored** and must never be committed.

### 6. Python dependencies (for document generation)

```bash
python3 -m pip install --user python-docx reportlab python-pptx
# optional: matplotlib fpdf2 pandas openpyxl
```

### 7. Java scraper (optional)

```bash
cd src-tauri/java-scraper
mvn -q package
cd -
```

### 8. Run in development

```bash
npm run tauri dev
```

Build distributable packages:

```bash
npm run tauri build
```

Bundling is enabled (`bundle.active` is `true` in [tauri.conf.json](file:///home/seerblazej/Projects/atlas_overhaul_phased/src-tauri/tauri.conf.json)) with the Linux targets `appimage`, `deb` and `rpm`, so a build produces, under `src-tauri/target/release/bundle/`:

```text
deb/Atlas_1.0.0_amd64.deb
rpm/Atlas-1.0.0-1.x86_64.rpm
appimage/Atlas_1.0.0_amd64.AppImage
```

(Exact filenames use your CPU architecture, e.g. `aarch64`.) The AppImage is a portable single-file build; `.deb` and `.rpm` are the native installers used by `install.sh`.

Rust-only checks:

```bash
cd src-tauri
cargo check
cargo test
cargo fmt --check
```

---

## Built-in tools, permissions and external MCP

Built-in Atlas tools are registered directly with the agent. Tool selection does not generate embeddings, search a vector index, or retrieve tool schemas from RAG. The SurrealDB `tools` table now stores only the administrator-facing registry, access policy and audit identity. Startup removes the obsolete tool/reminder embedding fields.

External MCP tools use a separate lazy-discovery path so a connected server does not inject its complete tool catalogue into every prompt:

1. Sign in with an administrator account and open **Admin → MCP servers**.
2. Add either an HTTP / Streamable HTTP endpoint or a local stdio command. Supply optional HTTP headers or stdio environment variables as JSON.
3. Select **Test & refresh tools**. Atlas lists the server's tools and caches their descriptions and input schemas.
4. Open **Admin → Tool access** to enable/disable each discovered tool, set role defaults, and apply per-user **Allow**, **Deny**, or **Inherit** overrides.

At runtime, the agent receives only two small MCP dispatcher tools. It searches the cached catalogue using bounded lexical matching, sees the relevant external schemas only when needed, and calls the selected server tool by its exact returned key. Atlas rechecks the remote tool's access policy and server status before invocation. Built-in tools remain ordinary direct tool calls.

**Permission precedence:** a global tool disable or inactive MCP tool always denies access. Otherwise, an explicit per-user override replaces that user's role default; without an override, the role policy applies. Choosing **Inherit** removes the per-user override.

**Security:** only connect MCP servers you trust. Stdio servers run as local processes with the same OS permissions as Atlas. HTTP headers and stdio environment values are stored in the local SurrealDB database as entered; this implementation does not encrypt those credentials at rest. Prefer environment-based secrets for stdio servers and protect the local Atlas data directory.

Long-term memory remains a separate optional vector-memory feature. Its embedding model is not used to choose or execute built-in tools, perform reminder keyword searches, or discover external MCP tools.

---

## Configuration reference

| Variable | Default | Description |
|---|---|---|
| `ATLAS_SLM_NUM_CTX` | `8192` | Local model context window (clamped 2048–32768). |
| `ATLAS_SLM_KEEP_ALIVE` | `2m` | Idle keep-alive before the active local model is unloaded. |
| `ATLAS_AGENT_MAX_TURNS` | `12` | Maximum model calls (incl. retries) in multi-step agent work. |
| `OPENROUTER_API_KEY` | — | Enables the OpenRouter provider when set. |
| `ATLAS_STT_MODEL_DIR` | cwd default | Absolute path to the Sherpa-ONNX Parakeet STT folder. |
| `ATLAS_TTS_MODEL_DIR` | cwd default | Absolute path to the Sherpa-ONNX Pocket TTS folder. |
| `ATLAS_AUTO_INSTALL_PYTHON_DEPS` | unset | Set to `1` to let Atlas `pip install --user` missing document deps on demand. |

---

## Project structure

```text
.
├── index.html                 # Vite entry
├── package.json               # Frontend manifest
├── vite.config.js             # Dev server on 127.0.0.1:1420
├── install.sh                 # End-user installer (downloads the release package)
├── install-dev.sh             # Development setup (clone + build + run)
├── src/                       # React frontend
│   ├── App.jsx                # App shell + workspace
│   ├── components/            # Chat, panels, auth, admin, voice UI
│   ├── hooks/                 # useChat, useToast
│   └── constants/             # models, helpers
└── src-tauri/
    ├── Cargo.toml
    ├── tauri.conf.json        # Tauri window/build config
    ├── capabilities/          # Tauri v2 permissions
    ├── prompts/               # System prompts + document templates
    ├── schemas/               # Tauri generated schemas
    ├── java-scraper/          # Standalone Maven scraper CLI
    └── src/
        ├── lib.rs main.rs     # Tauri commands & entry point
        ├── providers/         # ollama, openrouter, router, pipeline, settings, history
        ├── tools/             # command/python exec, document(+_builder.py), web, firewall, memory
        ├── database/          # schema, users_db, chat_store, memory, tool_calls
        ├── voice/             # stt.rs, tts.rs
        └── reminders.rs       # In-process reminder scheduler
```

---

## Data storage & privacy

- The SurrealDB store is created in an OS-appropriate data directory (`%LOCALAPPDATA%\Atlas\AtlasDB` on Windows, `$XDG_DATA_HOME/Atlas/AtlasDB` or `~/.local/share/Atlas/AtlasDB` elsewhere) — not in the repository. It is git-ignored (`AtlasDB/`).
- Model weights, reference audio and Sherpa-ONNX folders are git-ignored and are never bundled with the source.
- Secrets (`.env`, API keys) are git-ignored. Provide `OPENROUTER_API_KEY` via your environment or local `.env` only.

---

## Troubleshooting

- **Reminders not firing when the app is closed** — the scheduler is in-process; keep Atlas running and signed in for due reminders to be processed.
- **No TTS audio** — verify `ATLAS_TTS_MODEL_DIR` points to the exact folder layout and that an audio output device is available; text chat continues regardless.
- **`ModuleNotFoundError` when generating documents** — install the Python deps (step 6) or set `ATLAS_AUTO_INSTALL_PYTHON_DEPS=1`.
- **Ollama HTTP completion errors with large models** — lower `ATLAS_SLM_NUM_CTX` or use a smaller model tag.
- **Semantic long-term memory unavailable** — built-in tools and reminder operations do not depend on embeddings. The optional `remember_information` and semantic memory recall features require the configured Ollama embedding model; tool selection and external MCP discovery use direct registration and bounded lexical matching.
- **Chat titles remain generic** — install `qwen3.5:0.8b`; Atlas uses a short fallback title if the model is unavailable.
- **OpenRouter models missing** — ensure `OPENROUTER_API_KEY` is set and non-empty.

---

## License

GNU General Public License v2.0. See [LICENSE](file:///home/seerblazej/Projects/atlas_overhaul_phased/LICENSE).
