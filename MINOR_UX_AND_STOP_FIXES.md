# Minor UX and cancellation fixes

## Clickable links
- Markdown links in assistant replies and rendered admin tool/research logs invoke the `open_external_url` Tauri command.
- Research-panel source links use the same command.
- The command accepts only `http` and `https` URLs and opens them with the platform default browser.

## Admin system logs
- Tool calls and research records are compact collapsible tiles.
- Arguments, results, summaries and retrieved text use the existing Markdown renderer (including GFM and syntax-highlighted fenced code).
- Usernames are shown as a highlighted label in each tile header.

## Motion
- Added restrained entrance and interaction transitions for messages, research cards, admin rows, and log disclosures.
- Honors `prefers-reduced-motion`.

## Stop generation
- The Ollama stream now selects between the next streamed item and a Tokio watch cancellation signal.
- Pressing Stop wakes the pending stream even if no new token is arriving. Breaking drops Rig's stream and its underlying HTTP response connection; Ollama treats the closed client connection as a generation cancellation.
- The cancellation state is cleared only after the next Ollama turn acquires the serialized turn lock, preventing a newly submitted turn from clearing the previous turn's stop request while it is still unwinding.
- OpenRouter retains its existing cooperative cancellation behavior.

## Validation
- All 20 JavaScript/JSX source files passed TypeScript transpile parsing.
- Full Vite and Rust builds were not run in this environment: frontend dependencies are not installed/cached, and Cargo/rustc are unavailable.
