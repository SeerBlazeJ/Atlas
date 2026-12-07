# Atlas Update Log — 2026-09-30

## Scope

This revision was built from the user's updated `atlas-latest(1).zip`, the verbose PPTX-failure chat log, and the supplied one-slide Linux-kernel PPTX. The goal was not merely to enlarge the SLM prompt, but to remove deterministic workflow failures and make the SLM responsible only for the parts that actually benefit from model judgment.

## Evidence from the supplied test log

The supplied conversation showed a normal “make a PowerPoint on the history of the Linux kernel” request being routed into a research pipeline, followed by a generated Markdown outline and a claimed PPTX. The supplied PPTX itself contains only a title slide. The follow-up attempt then searched using the user's corrective sentence instead of the original topic, stopped on unreadable results, and did not produce the requested corrected deck.

The same log records failures around cross-chat memory for Rex, speech start-up, Fedora-version follow-up resolution, multi-step Python execution, and a larger Gemma local model causing an Ollama HTTP completion error.

## Major fixes

### 1. Document generation is now content-driven and format-generic

`src-tauri/src/tools/document.rs` remains the single rich-document entry point. The model supplies title, format and complete Markdown; the fixed builder serializes that content to DOCX, PDF or PPTX.

No report-specific content or Linux-kernel deck content is hardcoded into the renderer.

The builder accepts headings, paragraphs, bullets, numbered lists, bold text and Markdown tables. PPTX sections are created from Markdown headings instead of a hardcoded slide count.

### 2. PPTX generation has post-save validation

`src-tauri/src/tools/document_builder.py` now re-opens the generated presentation after saving and validates:

- content was actually turned into content slides;
- the resulting PPTX has at least one content slide when content was supplied;
- expected section titles survived into the saved presentation.

This specifically protects against the observed “Markdown says eight slides but PPTX contains one slide” failure.

A regression deck containing eight content sections produced **9 slides total**: 1 title slide + 8 content slides.

### 3. Follow-up document requests no longer contaminate the research query

The pipeline now strips presentation/document boilerplate from search queries and preserves the original topic. A follow-up such as “make the PPT proper” therefore does not become a search for “the contains only 1 title make it proper”.

### 4. Conversation-history document conversion is deterministic

Explicit requests to turn the conversation/previous answer into a DOCX, PDF or PPTX can bypass the general classifier. The pipeline receives the earlier substantive answer directly rather than depending on a small model to rediscover it.

### 5. “Research + file” completes the full workflow

A requested file is not treated as optional after research. The pipeline runs planning/research/reading/writing and then calls `create_document`. A readable-source failure stops the research answer instead of filling missing facts with model invention, but a successful research stage proceeds to artifact creation in the same workflow.

### 6. Long-term memory is truly cross-chat for explicit facts

An explicit `remember` request is now stored globally rather than attached only to the current conversation. This fixes the failure mode where a fact could be written but disappear when the user opened a new chat.

The stored fact is the complete user statement supplied to the memory tool, preserving relationships such as “Rex is my dog” instead of only saving an isolated attribute such as “Rex is a German Shepherd”.

### 7. Memory is no longer blindly injected when recall is weak

Vector recall is still best-effort and does not block a turn. A lexical overlap filter now removes retrieved memories that have no meaningful relationship to the current query. This reduces unrelated-memory contamination for generic questions such as “what time is it”.

No arbitrary vector-score cutoff was introduced because the score scale depends on the configured vector-store distance function.

### 8. OpenRouter receives relevant long-term memory

The OpenRouter path now performs the same best-effort memory recall and supplies the retrieved snippets to the model with a clear “use only when directly applicable” instruction.

### 9. OpenRouter model lookup no longer assumes catalog sort order

The old binary-search lookup depended on `TEXT_MODEL_STORE` remaining lexicographically sorted forever. It now performs a tiny linear lookup, which is deterministic and remains correct if the UI catalog is reordered.

### 10. Local SLM history and model memory pressure are bounded

The local SLM path now:

- caps the history window based on `ATLAS_SLM_NUM_CTX`;
- clips individual historical messages;
- serializes local SLM turns with a process-wide lock;
- unloads the previously selected SLM when switching models;
- caps model discovery at a configured RAM-size threshold;
- bounds multi-step agent turns;
- keeps the decision model separate from the selected SLM.

These changes address context truncation and model-swap failures without pretending that a small model can safely carry an unbounded context window.

### 11. Mid-turn Ollama failures preserve conversation continuity

A stream failure or max-turn condition no longer necessarily propagates as a fatal command error that causes the UI to treat the next user message as a brand-new context. Atlas now saves a user-visible failure message/partial answer so a follow-up such as “go on” retains the conversation thread.

### 12. Search query rewriting resolves references

When a web-search route receives a query such as “the previous version” or “is it good for Rex”, the SLM gets the conversation and recalled facts and is instructed to emit one precise query while preserving exact names, versions and years.

### 13. Tool workflow instructions now match the actual architecture

The complex-agent prompt consistently instructs Atlas to use `create_document` for normal DOCX/PDF/PPTX creation and `execute_python` only for custom code, charts or layouts not covered by the builder.

A stale hardcoded developer-home path was removed from the complex-agent prompt. The prompt now refers to the current user's `~/Documents` directory.

The prompt also no longer asks the model to expose chain-of-thought with `<think>` tags. Private reasoning is kept internal; normal user-visible output remains the useful result plus approved progress markers.

### 14. Frontend stream-marker parsing was hardened

The UI parser accepts the current explicit open/close marker format while retaining compatibility with the older single-bracket form for file, route, stage and tool markers. Generated-file cards therefore do not depend on fragile JSON regex termination.

### 15. Voice input/output synchronization was hardened

The browser-side STT stream now installs the event listener before streaming begins, serializes audio IPC calls, waits for queued audio to flush before stopping, and performs backend cleanup on component teardown. The backend voice path resamples captured audio to the STT model's expected sample rate.

### 16. Database persistence no longer depends on the process working directory

Atlas now places SurrealDB in an OS-appropriate persistent application-data directory (`LOCALAPPDATA` on Windows, otherwise `$XDG_DATA_HOME/Atlas` or `~/.local/share/Atlas`). This avoids the previous relative `AtlasDB` path changing when Atlas is launched from a different directory.

### 17. Generated-file opening is safer on Windows

The Windows path now invokes `explorer.exe` directly instead of passing the generated path through `cmd /C start`, avoiding shell parsing edge cases.

### 18. Reproducible frontend scaffolding was restored

The source archive was missing the Vite entry/config and package manifest required by the Tauri `beforeBuildCommand`. `index.html`, `package.json` and `vite.config.js` are now present and agree with `src-tauri/tauri.conf.json` (`npm run build`, `../dist`).

## “Generally intelligent” via deterministic orchestration + a small prompt

The approach is feasible and is the architecture used by this revision, with an important boundary:

**Do not try to make the SLM itself perform routing, memory retrieval, workflow management, artifact serialization, error recovery and tool safety entirely through system-prompt instructions.**

Instead:

`user -> deterministic intent guards -> small router -> specialized workflow -> SLM`

The system prompt supplies high-leverage behavioral rules: understand references, use real tools, verify outputs, preserve facts and never claim work that did not happen.

Code supplies guarantees that a small model should not be expected to produce reliably: route selection for explicit intents, memory scope, file-format dispatch, artifact verification, context limits, retries/failure handling, path rules and model lifecycle.

This can make Atlas *behave* much more like a generally capable assistant because the visible behavior is the composition of reliable subsystems. It does not turn the underlying SLM into a generally intelligent reasoner, and the system should not claim that it does.

## External/API research used during the audit

### Rig 0.42 vector-store API

Atlas depends on Rig 0.42. Its `VectorStoreIndex::top_n` API takes a `VectorSearchRequest` and returns scored vector hits. The memory implementation was aligned with that API rather than using an obsolete `(query, n)` call pattern.

### python-pptx

The PPTX builder uses python-pptx's presentation/slide collection and re-opens the saved presentation for validation. This is used as an invariant check on the actual file rather than trusting the model's claim that a deck was created.

### 18. Rich document generation is now template-first and renderer-driven

The document path now uses a fixed Markdown contract per output type:

- `src-tauri/prompts/document_templates/docx.md`
- `src-tauri/prompts/document_templates/pdf.md`
- `src-tauri/prompts/document_templates/pptx.md`

The normal agent can retrieve the selected contract through `get_document_template`. The autonomous multi-stage pipeline injects the same template into the section and final-Markdown workers, so the SLM writes content/structure instead of Python document code.

`src-tauri/src/tools/document_builder.py` is now a deterministic rich renderer. DOCX receives styled headings, tables, hyperlinks, callouts, a title page and page numbers. PDF receives print-friendly typography, tables, callouts and page numbers. PPTX uses a 16:9 custom layout with a title slide, section slides, real tables, card layouts for grouped content, footers and deterministic overflow splitting. Generated artifacts are reopened/validated before success is reported.

The older duplicate `src-tauri/src/providers/report_builder.py` was removed to leave one document renderer and one Markdown contract.

### Validation for this update

The fixed builder was exercised in this environment with a Markdown sample containing headings, paragraphs, bold/code/link inline markup, bullets, numbered lists, a table and a quote. DOCX, PDF and PPTX all generated successfully; DOCX reopened as a valid package, PDF had a valid PDF header, and PPTX reopened successfully with a title slide plus four content slides. Representative DOCX/PPTX pages were also rendered through LibreOffice for visual inspection.

A full Rust build could not be executed because this environment does not provide `cargo` or `rustc`; the Python renderer and artifact-level tests were run instead.

## Validation performed in this environment

### Document builder regression

A Markdown test with 8 content sections was passed through the real fixed builder.

Result:

- PPTX: **9 slides** (title + 8 content slides)
- DOCX: generated successfully, non-empty and reopenable
- PDF: generated successfully and non-empty
- PPTX: generated successfully and reopenable

The supplied faulty Linux-kernel PPTX was also inspected separately and confirmed to contain only **1 slide**, matching the user's observation.

### Build limitation

A full Rust build could not be executed because this environment does not have `cargo`/`rustc` installed.

The frontend command was attempted, but the supplied working dependency tree does not contain the Vite executable (`npm run build` fails with `vite: not found`). The source scaffolding and package manifest are present in the revision, but a successful frontend compilation therefore could not honestly be claimed here.

## Packaging

The distributed source archive excludes generated `node_modules`, Rust `target`, Python bytecode caches and temporary build artifacts. The package includes the source, frontend manifests, Tauri configuration, prompts, document builder, database, routing, pipeline, voice and provider code.

## 19. Phase 2 agent architecture retained with Phase 3 data/UI refinements (November 26, 2026)

This update uses the supplied **Phase 2 archive as the source baseline**. The Phase 2 routing, planning, direct-call handling, multi-agent pipeline, Rig multi-turn agent loop, model streaming, and response handling were retained. The Phase 3 `providers/pipeline.rs` and its changed agent orchestration were not copied over.

### Response-scoped tool activity

- Added a response/turn identifier to assistant messages and tool-call audit records.
- A Tokio task-local turn scope carries that identifier through the existing Phase 2 awaited tool/pipeline calls; the Phase 2 tool-call sites and agent-loop structure remain in place.
- Added a chat-activity reader that returns tool calls with their turn IDs. The message list groups those records under the assistant response that invoked them instead of showing one aggregate per-chat tool log.
- New chats are inserted before the first generation starts, so first-response tool calls and research records have a real chat foreign key. Failed first turns clean up their newly-created chat and dependent activity records.

### Right-side research panel

- Research queries remain scoped to their chat and are displayed in a dedicated right-hand panel, separate from the conversation history.
- Source titles are rendered as external links and validated to use HTTP or HTTPS URLs.
- Existing research summaries are still stored as text in SurrealDB; the UI extracts links from the existing `Title (URL)` summary format.

### Persistent tool registry and access policy

- All built-in Phase 2 tool descriptions are seeded into SurrealDB's `tools` table at startup without contacting the embedding model. Rig embedding vectors are cached lazily and refreshed when the description or embedding dimensions change.
- Added persisted `is_enabled` and `allowed_user_types` fields plus database helpers to read the registry and update per-tool access. Embedding refreshes preserve those administrator-managed values.
- Retrieval is bounded by a four-second timeout. With no stored restrictions, the original Phase 2 tool set is used as a fallback when retrieval is unavailable; when access restrictions exist or the registry cannot be read, the fallback does not re-expose restricted tools. Deterministic direct tool dispatch also checks the stored policy and audits denied calls.
- The registry access helpers are intentionally database APIs, not unauthenticated UI commands. They provide the persistence layer for a future authenticated admin screen without adding a new admin surface prematurely.

### Other database behavior

- Chat deletion now explicitly removes the chat's related `tool_calls` and `research_queries` rows before deleting the chat.
- Tool audit success checks distinguish non-zero shell/Python exit codes, blocked security operations, and offline search responses from successful tool execution.

### Validation for this update

- Parsed all 17 JavaScript/JSX source files with the installed TypeScript parser: no syntax errors were reported.
- A full `npm run build` could not be run because the archive does not include `node_modules` and Vite is not installed in this environment.
- A Rust compile/test could not be run because `cargo`, `rustc`, and `rustfmt` are not installed in this environment.

---

## Documentation-alignment update (2026-11-26)

- Added first-run administrator bootstrap, Argon2 password hashing, user registration/login/logout, in-memory sessions, user preferences, and account suspension.
- Added admin console views for users, persistent tool access policies, and recent tool/research audit records.
- Added per-user chat ownership enforcement and migration of pre-account unowned chats to the first registered user.
- Added reminder create/list/edit/delete, per-user RAG indexing/search, and in-app due notifications.
- Added explicit SurrealDB fields and references for the documented admin/users/chats/research_queries/tool_calls/tools/reminders/memories entities, plus admin management/review references.
- Preserved Phase 2 provider/agent files, Java scraper source, and firewall manager shell script byte-for-byte.
- See `DOCUMENTATION_ALIGNMENT.md` for the ERD/DFD mapping, deliberate guest-role boundary, and validation notes.
