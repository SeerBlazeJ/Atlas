# Atlas implementation plan — Qwen3.5-4B baseline

## Active constraints and decisions

- Qwen3.5-4B is the preferred local model when installed; the user may select another installed Ollama model.
- Ollaya is removed. No second resident classifier model is introduced.
- The existing Java web scraper and firewall-manager shell script are preserved; this phase does not replace either.
- Current conversation remains in `chats` and is passed as conversation history.
- Long-term user facts remain in the existing local vector-memory path.
- Multi-step execution plans are transient for the duration of a request. **No `tasks`, `task_steps`, or task-state persistence table is added.**
- Tool execution results and research query results are recorded in the documented `tool_calls` and `research_queries` tables.
- One local model inference request is active at a time. Parallel task execution is deferred.
- The report's future modules (multimodal file understanding, scam/deepfake detection, predictive suggestions) remain deferred.

## Phase 1 — local model foundation

1. Remove Ollaya startup, daemon lifecycle, model warmup, and routing.
2. Prefer `qwen3.5:4b` when it is installed without hiding other installed model tags.
3. Use deterministic routing for explicit, low-risk intents and the selected SLM for ambiguous or compound requests.
4. Keep a single local inference lock and unload the previously selected model when switching models.

**Acceptance checks:** no executable Ollaya references; Qwen default selection is present; other local tags remain selectable.

## Phase 2 — hybrid task orchestration

1. Route simple explicit requests deterministically in Rust.
2. For compound requests, ask the selected SLM for a strict JSON plan with a goal, ordered steps, capability labels, and success checks.
3. Validate the plan in Rust (known capability labels, 1–8 steps, bounded text, no executable content in the plan).
4. Pass the plan as an ordered execution contract to the bounded local tool loop; actual actions must be grounded in tool results.
5. Persist each completed tool call, arguments, result, status, timestamp, and available chat/tool references in `tool_calls`; do not add task-state tables or inject raw tool traffic into normal chat history.
6. Record research queries, summaries, scraped material, timestamps, and chat references in `research_queries`.
7. Bound the agent loop with the user's configurable maximum-turn setting; retain one inference worker.

**Acceptance checks:** planner output is schema-validated; invalid plans fall back to the ordinary bounded tool loop; tool results are audited; tool results remain outside ordinary chat history; no task-state table exists.

**Current limitation:** this is plan-guided orchestration, not a durable per-step state machine. The ordered plan is included as an execution contract, while the SLM's tool loop still chooses among the registered tools. Strict step-by-step tool whitelisting and restart/resume are intentionally not claimed as complete.

## Phase 3 — JSON-first document generation

1. Use a strict typed JSON document specification for model-to-renderer content; Markdown is not accepted as a renderer input contract.
2. Validate title, subtitle, sections, typed blocks, list sizes, table dimensions, source references, and total content bounds in Rust and Python.
3. Render DOCX, PDF, and PPTX through fixed format-specific Python renderers; never ask the SLM to write renderer code.
4. Preserve tables, lists, quotes, dividers, and content following tables in PPTX output.
5. Reopen the produced file and validate required text and structural content before reporting success.
6. Keep all model-facing document templates, system prompts, and skill instructions aligned to the JSON `DocumentSpec`; ordinary chat responses may still use Markdown, but document payloads may not.

**Acceptance checks:** fixture generation and content extraction pass for DOCX, PDF, and PPTX; malformed or unknown JSON fields fail with an actionable error; the file path is reported only after validation.

## Phase 4 — model-aware runtime settings UI

1. Provide safe default settings and per-model user preferences.
2. Expose temperature, top-p, top-k, min-p, repeat penalty, context length, output-token limit, CPU thread count, batch size, random seed, and maximum agent turns.
3. Query Ollama `/api/show` for each selected local model and use its thinking `values` and `default` metadata when available.
4. Represent switchable thinking, named effort levels, always-on reasoning, and unsupported/no-metadata behavior distinctly. Do not send a `think` value not advertised by the model.
5. Clamp and validate settings in Rust; UI controls are not a trust boundary.
6. Keep settings local to the selected model and keep remote-provider handling separate.
7. Treat Ollama `/api/show` metadata as authoritative. Model-family fallback profiles are conservative and must not offer a user-selectable control unless the model family is known to expose one.

**Acceptance checks:** model metadata takes precedence over family fallbacks; unsupported models receive no `think` parameter; user values are clamped and passed to the local generation path; defaults work without configuration.

## Phase 5 — documented database entities and audit storage

1. Ensure the documented entities exist: `admin`, `users`, `chats`, `research_queries`, `tool_calls`, `tools`, `reminders`, and `memories`.
2. Define the report's documented fields and references, including tool-call input/output/status and research query content.
3. Keep the existing `documents` table as a physical compatibility layer for the current `rig-surrealdb` vector store; the documented `memories` entity is declared separately.
4. Do not add task-state tables.
5. Do not claim authentication/reminder workflows are implemented merely because their tables are declared.

**Known schema compatibility notes:**

- The report describes integer primary keys and integer foreign keys. This application uses SurrealDB record IDs (`record<table>`) as physical identifiers and relations. The logical entities and their fields are declared, but the physical key representation is not byte-for-byte identical to the report's SQL-style dictionary.
- The current chat store represents `messages` as an array of message objects, whereas the report describes serialized messages as text. The array representation is retained to avoid breaking existing chat records.
- The active Rig vector-store integration still stores long-term vector memory in the `documents` compatibility table. The documented `memories` table and its fields are declared, but migrating the live vector-store adapter to that entity is a separate compatibility change and is not claimed as complete.
- Vector embeddings are represented as numeric arrays for SurrealDB/Rig compatibility rather than SQL `BLOB` fields.
- `user_id` references on tool-call records remain null until the documented authentication/user workflow is wired into the application. The chat reference is populated when a valid chat record ID is available.
- Tool calls are currently written as completed `success` or `failed` audit records after execution. A pre-execution `pending` row/update lifecycle is not implemented.

## Phase 6 — verification and release

1. Rust: `cargo fmt --check`, `cargo test`, and `cargo check` on a machine with Rust and Tauri system dependencies.
2. Frontend: `npm ci` and `npm run build`.
3. Python: byte-compile the renderer and generate/reopen DOCX, PDF, and PPTX fixtures containing paragraphs, lists, quotes, tables, sources, and content after tables.
4. Database: start against a disposable SurrealDB store; verify schema declarations and insert/read `tools`, `tool_calls`, and `research_queries` rows.
5. End-to-end: compound plan → tool calls → answer; web research → JSON spec → DOCX/PDF/PPTX; switch models/settings; verify unsupported/mandatory/switchable/named thinking behavior.
6. Record every check as pass, fail, or not run. Do not claim complete build validation when a toolchain is unavailable.

**Current environment results:** Python renderer byte-compilation passed. DOCX, PDF, and PPTX fixture generation plus text/content validation passed, including rejection of malformed/unknown JSON fields. The Java scraper and firewall-manager script were not changed in this phase. Rust compilation/tests were not run because `cargo`/`rustc` are unavailable in the build environment. The frontend production build was not run successfully because the checkout does not have the Vite dependency installed (`vite: not found`). SurrealDB startup and live Ollama generation were not available for end-to-end verification.

**Runtime transport caveat:** the project currently pins Rig 0.42.0. Runtime settings are passed through Rig's `additional_params`, but a live Ollama test is still required to prove that all Ollama-specific request fields (`num_ctx`, `num_thread`, `num_batch`, `think`, etc.) are serialized to the expected native endpoint by this pinned version. Current Rig documentation describes provider-specific native Ollama routing and explicitly distinguishes `/api/chat` from `/v1/chat/completions`; do not treat settings delivery as verified until the live request payload is inspected. See https://rig.rs/docs/integrations/model_providers/local_models and the Rig 0.44 migration notes.

## Deferred

- Persistent task-state storage and cross-restart resume.
- Multiple concurrent model generations or task execution.
- Four-chat memory compression/compaction.
- Strict capability-specific tool whitelisting at every plan step.
- Replacing the Java scraper or firewall manager script.
- New authentication/reminder application workflows, unless brought into a separate scope.
- Multimodal file understanding, scam/deepfake detection, predictive suggestions, and larger-model escalation.
