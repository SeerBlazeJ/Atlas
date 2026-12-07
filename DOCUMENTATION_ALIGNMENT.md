# Atlas documentation-alignment update

This update is based on `Atlas_Merged(2).pdf`, especially the ERD on printed page 22, the Admin/User/Guest DFDs on printed pages 12–14, and the database dictionary on printed pages 23–27.

## Implemented database entities and relationships

| Documented entity | Atlas implementation | Relationship / use |
|---|---|---|
| `admin` | First-run administrator bootstrap and Argon2 password hashes | Admin identity is referenced by user/tool management and audit-review fields |
| `users` | Sign-up, login, logout, profile preferences, suspension state | User owns chats and reminders; admin manages user status |
| `chats` | Chat records carry the authenticated user's record reference | One user owns many chats; reads/updates/deletes are owner-checked |
| `research_queries` | Existing research persistence, chat-scoped | Each query references its chat; `reviewed_by` records admin review |
| `tool_calls` | Existing per-response audit records plus authenticated user reference | Each call references its chat, user and tool; `reviewed_by` records admin review |
| `tools` | Persistent SurrealDB registry with enablement, role allow-list and sudo metadata | Tool calls reference registry records; admin access changes persist in `managed_by` |
| `reminders` | Create/list/edit/delete, user ownership, recurrence metadata and due notifications | One user owns many reminders |
| `memories` | Logical schema entity and documented fields | RAG vector-store implementation continues to use `documents` as permitted |

SurrealDB record IDs are used as relational references. Numeric `user_id` and `admin_id` attributes are also retained where documented. This is the allowed ID-type implementation exception. The schema stores `chats.messages` as serialized JSON text to match the dictionary; startup migrates existing Phase-2 array values to that representation before enforcing the field type.

## DFD coverage

### Admin DFD

- **Authentication:** first-run admin setup and password-verified admin login.
- **User Management:** list users, suspend/activate accounts, record the managing admin, and revoke active sessions when a user is suspended.
- **Tool Management:** inspect the persistent tool catalogue, enable/disable tools, and change the allowed user roles. These settings survive catalogue/embedding refreshes.
- **System Logs & Reports:** inspect recent tool calls and research queries; viewing the report records the reviewing admin.

### User DFD

- **Authentication:** sign-up, login and logout.
- **Chat Messaging:** chat history is stored and listed per authenticated user; another user's chat ID cannot be used to load, rename, delete, or inspect activity.
- **Profile Management:** runtime preferences are persisted in `users.preferences_json`.
- **Reminder Management:** user-owned reminder CRUD, recurrence metadata, semantic reminder search through the existing SurrealDB/RAG vector store, and in-app due notifications.
- **Research Query Processing / Tool Invocation:** the existing Phase 2 agent, research and tool-call flows are retained; their records are tied to the active chat, response and user audit context.
- **Memory Management:** the existing `documents`-backed RAG implementation remains in place; the documented `memories` entity is declared in the schema.

## Deliberate boundaries

- The Phase 2 agent/provider architecture and its tool loop were not modified.
- The Java web scraper and `firewall_manager_advanced.sh` were not modified.
- The guest DFD's distinct guest-role tool invocation is not enabled in this update. The existing Phase 2 tool retrieval layer resolves access using the `user` role internally; changing it to enforce a separate guest role would require editing the protected agent/provider path. Guest access is therefore not presented as implemented rather than weakening tool isolation.
- The RAG backing table remains `documents`, as explicitly permitted.

## Validation performed

- All 20 frontend JavaScript/JSX files passed TypeScript transpilation syntax checks.
- Changed Rust files passed delimiter/structure sanity checks.
- Protected Phase 2 provider files, the Java scraper source, and the firewall manager shell script were SHA-256 checked before and after; hashes are unchanged.
- A full Vite build and Rust/Cargo compile were not run: frontend dependencies are not installed in this environment and the environment has no Cargo/rustc toolchain. Runtime/database integration tests remain for the combined test pass.
