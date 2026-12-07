# Atlas agent/UI enhancement validation notes

## Checks completed in this build environment

- JavaScript/JSX syntax transpilation: passed for 16 source files.
- Python byte-compilation: passed for `src-tauri/src/tools` and `src-tauri/src/providers`.
- Static source review: chat activity command wiring, per-chat research-context injection, sidebar source list, persisted tool activity panel, planner gate, helper-model JSON extraction/title code, Rig retrieved-tool registration, tool embedding cache, and chat-child cleanup were inspected.
- Java scraper and firewall-manager shell script were not edited.

## Checks not completed here

- `cargo fmt --check`, `cargo check`, and `cargo test`: not run because `cargo`, `rustc`, and `rustfmt` are not installed in this environment.
- `npm run build`: not run. The repository does not include a package lock file, `npm ci` therefore cannot run, and `npm install` timed out in this environment. `node_modules` is not included in the source archive.
- Live SurrealDB integration, live Ollama model inference, helper-model extraction, and full Tauri end-to-end test: not available here.

## Important implementation boundaries

- Hybrid planning is deliberately gated to likely cross-capability tasks, but the plan is still an execution contract supplied to the agent rather than a step-by-step state machine enforced by Rust.
- Tool retrieval uses Rig 0.42.0's `ToolEmbedding` / `retrieved_tools` interface and caches vectors in `tools.embedding`; it falls back to the complete built-in tool set if the embedding index cannot be built.
- Per-chat web research is stored in `research_queries` and only matching chat records are injected into that chat's prompts. Extracted webpage content is marked as untrusted evidence in the prompt.
- Tool activity is stored in `tool_calls` and loaded when reopening a chat. Chat deletion removes child tool-call and research-query rows.
- The auxiliary `qwen3.5:0.8b` model is lazily requested for title and durable-fact extraction and unloaded immediately. If the model is not installed or unavailable, title generation uses a deterministic fallback and automatic extraction is skipped.
- Existing long-term memory still uses the current Rig/SurrealDB `documents` compatibility store; migrating that adapter to the ERD's `memories` table is not part of this update.
