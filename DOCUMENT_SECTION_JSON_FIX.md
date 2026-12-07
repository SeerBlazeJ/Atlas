# Document section JSON normalization fix

## Root cause

The section-writer prompt requests a top-level object with a `blocks` array. Small local models can instead wrap the generated section under its heading (for example, `{ "background": { "blocks": [...] } }`), return the content as a single `background` field, encode JSON inside a JSON string, or omit the block `type`. The previous parser accepted only the exact canonical shape and aborted the whole document at the first mismatch.

## Changes

- Normalize a single section-heading wrapper such as `background` and `heading`/`background` variants.
- Accept a JSON-encoded JSON response, optional short preambles, and Markdown code fences.
- Infer an unambiguous paragraph, bullet/numbered list, quote, or table when the model omits `type`.
- Accept common block-type aliases (`bullets`, `ordered_list`, `blockquote`, and similar).
- Keep strict deserialization for explicitly typed blocks and reject ambiguous content instead of silently inventing a shape.
- Make the retry prompt explicitly state that `heading` must not be used as a JSON property and show the exact required structure.
- Add regression tests for the `background` wrapper error, missing block types, encoded JSON, and fenced JSON.

## Validation

The Rust test cases are included in `src-tauri/src/providers/pipeline.rs`. They could not be executed in this build environment because `cargo`/`rustc` are not installed. Run `cd src-tauri && cargo test` and `cargo check` on the development machine.
