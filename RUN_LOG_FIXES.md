# Atlas tool-call and document-generation fixes

This patch is based on `Atlas_phase3_UI_Reminders_Voice-compilation_fixed.zip`.

## Fixes

1. **Document-intent routing:** requests such as “write a Word report on ...” now route into the structured research-and-document pipeline instead of relying on the local model to orchestrate the entire job in one generic tool loop.
2. **Document argument compatibility:** `create_document` accepts either the normal `document` JSON object or a JSON-encoded object string. It infers a missing block discriminator only when the block shape is unambiguous (`text` -> paragraph, `items` -> bullet list, `headers` + `rows` -> table, `text: null` -> divider). All normalized content still passes the existing strict `DocumentSpec` validation and renderer validation.
3. **Canonical document title:** `document.title` is authoritative; an optional outer title no longer causes an otherwise valid document to be rejected when the two titles differ.
4. **Tool-result correlation:** native Rig, direct-tool and deterministic-pipeline calls, executing markers, streamed results, and persisted audit metadata are matched with a unique call ID. This prevents out-of-order results from being displayed or audited against the wrong tool. The React parser remains compatible with older messages and also decodes generated-file markers inside correlated tool results.
5. **Web-search defaults:** `max_results` is optional (defaults to 3), bounded to 1–10, and empty queries are rejected with a clear error.
6. **Prompt guidance:** the embedded system prompt and skills now clearly specify the structured document contract. The document planner is instructed to interpret “last/latest” against the current date; relative-recency requests also replace the planner’s potentially stale year-specific queries with three current-date-scoped searches.

## Validation performed in the patch environment

- 20 JavaScript/JSX files parsed successfully with the installed TypeScript parser.
- JSON files and `src-tauri/Cargo.toml` parsed successfully.
- Protected firewall manager shell scripts and the Java scraper directory were not modified.

Rust compilation and Rust unit tests were not run in the patch environment because `cargo`, `rustc`, and `rustfmt` are not installed. Run `cargo test` and `cargo check` from `src-tauri/` on the development machine before the regression test pass.
