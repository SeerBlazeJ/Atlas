use crate::providers::structures::ChatMessage;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use surrealdb::{
    engine::local::Db,
    types::{RecordId, SurrealValue},
    Surreal,
};

#[derive(Serialize, Deserialize, SurrealValue)]
struct LegacyChatMessages {
    id: RecordId,
    messages: Vec<ChatMessage>,
}

/// SurrealDB schema mirrors the Atlas report's Chapter 3 ERD and Chapter 4 dictionary.
/// `documents` is retained as the rig vector-store backing table; `memories` is the logical
/// documented entity. Surreal record IDs are used for relations (the documented SQL integer
/// identifiers are retained as user_id/admin_id attributes where applicable).
pub async fn ensure_schema(db: &Surreal<Db>) -> Result<()> {
    const TABLES: &[&str] = &[
        "DEFINE TABLE IF NOT EXISTS admin SCHEMALESS",
        "DEFINE TABLE IF NOT EXISTS users SCHEMALESS",
        "DEFINE TABLE IF NOT EXISTS chats SCHEMALESS",
        "DEFINE TABLE IF NOT EXISTS research_queries SCHEMALESS",
        "DEFINE TABLE IF NOT EXISTS tool_calls SCHEMALESS",
        "DEFINE TABLE IF NOT EXISTS tools SCHEMALESS",
        "DEFINE TABLE IF NOT EXISTS tool_permissions SCHEMALESS",
        "DEFINE TABLE IF NOT EXISTS mcp_servers SCHEMALESS",
        "DEFINE TABLE IF NOT EXISTS reminders SCHEMALESS",
        "DEFINE TABLE IF NOT EXISTS memories SCHEMALESS",
        "DEFINE TABLE IF NOT EXISTS documents SCHEMALESS",
    ];
    for statement in TABLES {
        db.query(*statement).await?.check()?;
    }

    // Remove the old Phase-2 array constraint before migrating values to the documented Text
    // representation. The field is redefined as a string below on every startup.
    db.query("REMOVE FIELD IF EXISTS messages ON TABLE chats")
        .await?
        .check()?;
    // Phase-2 stored chat messages as a Surreal array. The report specifies a serialized Text
    // field, so migrate existing rows to JSON strings before applying the stricter field type.
    let mut legacy = db
        .query("SELECT id, messages FROM chats WHERE type::is_array(messages)")
        .await?;
    let rows: Vec<LegacyChatMessages> = legacy.take(0)?;
    for row in rows {
        let serialized = serde_json::to_string(&row.messages)?;
        db.query("UPDATE $id SET messages = $messages")
            .bind(("id", row.id))
            .bind(("messages", serialized))
            .await?
            .check()?;
    }

    // Tool discovery no longer uses stored embeddings. Drop the obsolete vectors from the
    // tool registry and reminder records; the separate long-term memory vector store is retained.
    db.query("REMOVE FIELD IF EXISTS embedding ON TABLE tools; REMOVE FIELD IF EXISTS embedding ON TABLE reminders")
        .await?.check()?;

    // The logical memories entity has no rows in the current documents-backed RAG store;
    // refresh its constraints to the documented required embedding/user reference.
    db.query("REMOVE FIELD IF EXISTS embedding ON TABLE memories")
        .await?
        .check()?;
    db.query("REMOVE FIELD IF EXISTS user_id ON TABLE memories")
        .await?
        .check()?;

    const SQL: &[&str] = &[
        "DEFINE FIELD IF NOT EXISTS admin_id ON TABLE admin TYPE int",
        "DEFINE FIELD IF NOT EXISTS username ON TABLE admin TYPE string",
        "DEFINE FIELD IF NOT EXISTS password ON TABLE admin TYPE string",
        "DEFINE INDEX IF NOT EXISTS admin_username_unique ON TABLE admin FIELDS username UNIQUE",
        "DEFINE INDEX IF NOT EXISTS admin_admin_id_unique ON TABLE admin FIELDS admin_id UNIQUE",
        "DEFINE FIELD IF NOT EXISTS managed_by ON TABLE users TYPE option<record<admin>>",
        "DEFINE FIELD IF NOT EXISTS user_id ON TABLE users TYPE int",
        "DEFINE FIELD IF NOT EXISTS username ON TABLE users TYPE string",
        "DEFINE FIELD IF NOT EXISTS password ON TABLE users TYPE string",
        "DEFINE FIELD IF NOT EXISTS created_at ON TABLE users TYPE datetime",
        "DEFINE FIELD IF NOT EXISTS preferences_json ON TABLE users TYPE option<string>",
        "DEFINE FIELD IF NOT EXISTS user_type ON TABLE users TYPE string",
        "DEFINE FIELD IF NOT EXISTS is_suspended ON TABLE users TYPE bool",
        "DEFINE INDEX IF NOT EXISTS users_username_unique ON TABLE users FIELDS username UNIQUE",
        "DEFINE INDEX IF NOT EXISTS users_user_id_unique ON TABLE users FIELDS user_id UNIQUE",
        "DEFINE INDEX IF NOT EXISTS chats_user_updated ON TABLE chats FIELDS user_id, updated",
        "DEFINE INDEX IF NOT EXISTS reminders_user_trigger ON TABLE reminders FIELDS user_id, trigger_time",
        "DEFINE FIELD IF NOT EXISTS title ON TABLE chats TYPE string",
        "DEFINE FIELD IF NOT EXISTS messages ON TABLE chats TYPE string",
        "DEFINE FIELD IF NOT EXISTS updated ON TABLE chats TYPE datetime",
        "DEFINE FIELD IF NOT EXISTS user_id ON TABLE chats TYPE option<record<users>>",
        "DEFINE FIELD IF NOT EXISTS query_text ON TABLE research_queries TYPE string",
        "DEFINE FIELD IF NOT EXISTS summary ON TABLE research_queries TYPE option<string>",
        "DEFINE FIELD IF NOT EXISTS scraped_content ON TABLE research_queries TYPE option<string>",
        "DEFINE FIELD IF NOT EXISTS timestamp ON TABLE research_queries TYPE datetime",
        "DEFINE FIELD IF NOT EXISTS chat_id ON TABLE research_queries TYPE option<record<chats>>",
        "DEFINE FIELD IF NOT EXISTS reviewed_by ON TABLE research_queries TYPE option<record<admin>>",
        "DEFINE FIELD IF NOT EXISTS called_at ON TABLE tool_calls TYPE datetime",
        "DEFINE FIELD IF NOT EXISTS input_args ON TABLE tool_calls TYPE string",
        "DEFINE FIELD IF NOT EXISTS output_result ON TABLE tool_calls TYPE option<string>",
        "DEFINE FIELD IF NOT EXISTS status ON TABLE tool_calls TYPE string",
        "DEFINE FIELD IF NOT EXISTS chat_id ON TABLE tool_calls TYPE option<record<chats>>",
        "DEFINE FIELD IF NOT EXISTS user_id ON TABLE tool_calls TYPE option<record<users>>",
        "DEFINE FIELD IF NOT EXISTS tool_id ON TABLE tool_calls TYPE option<record<tools>>",
        "DEFINE FIELD IF NOT EXISTS turn_id ON TABLE tool_calls TYPE option<string>",
        "DEFINE FIELD IF NOT EXISTS reviewed_by ON TABLE tool_calls TYPE option<record<admin>>",
        "DEFINE FIELD IF NOT EXISTS tool_info ON TABLE tools TYPE string",
        "DEFINE FIELD IF NOT EXISTS is_sudo ON TABLE tools TYPE bool",
        "DEFINE FIELD IF NOT EXISTS user_type ON TABLE tools TYPE string",
        "DEFINE FIELD IF NOT EXISTS is_enabled ON TABLE tools TYPE option<bool>",
        "DEFINE FIELD IF NOT EXISTS allowed_user_types ON TABLE tools TYPE option<array<string>>",
        "DEFINE FIELD IF NOT EXISTS managed_by ON TABLE tools TYPE option<record<admin>>",
        "DEFINE FIELD IF NOT EXISTS source ON TABLE tools TYPE option<string>",
        "DEFINE FIELD IF NOT EXISTS mcp_server_id ON TABLE tools TYPE option<record<mcp_servers>>",
        "DEFINE FIELD IF NOT EXISTS mcp_tool_name ON TABLE tools TYPE option<string>",
        "DEFINE FIELD IF NOT EXISTS input_schema ON TABLE tools TYPE option<string>",
        "DEFINE FIELD IF NOT EXISTS active ON TABLE tools TYPE option<bool>",
        "DEFINE INDEX IF NOT EXISTS tools_tool_info_unique ON TABLE tools FIELDS tool_info UNIQUE",
        "DEFINE FIELD IF NOT EXISTS user_id ON TABLE tool_permissions TYPE record<users>",
        "DEFINE FIELD IF NOT EXISTS tool_name ON TABLE tool_permissions TYPE string",
        "DEFINE FIELD IF NOT EXISTS allowed ON TABLE tool_permissions TYPE bool",
        "DEFINE FIELD IF NOT EXISTS managed_by ON TABLE tool_permissions TYPE option<record<admin>>",
        "DEFINE FIELD IF NOT EXISTS updated_at ON TABLE tool_permissions TYPE datetime",
        "DEFINE INDEX IF NOT EXISTS tool_permissions_user_tool_unique ON TABLE tool_permissions FIELDS user_id, tool_name UNIQUE",
        "DEFINE FIELD IF NOT EXISTS name ON TABLE mcp_servers TYPE string",
        "DEFINE FIELD IF NOT EXISTS transport ON TABLE mcp_servers TYPE string",
        "DEFINE FIELD IF NOT EXISTS endpoint ON TABLE mcp_servers TYPE option<string>",
        "DEFINE FIELD IF NOT EXISTS command ON TABLE mcp_servers TYPE option<string>",
        "DEFINE FIELD IF NOT EXISTS args_json ON TABLE mcp_servers TYPE option<string>",
        "DEFINE FIELD IF NOT EXISTS headers_json ON TABLE mcp_servers TYPE option<string>",
        "DEFINE FIELD IF NOT EXISTS env_json ON TABLE mcp_servers TYPE option<string>",
        "DEFINE FIELD IF NOT EXISTS enabled ON TABLE mcp_servers TYPE bool",
        "DEFINE FIELD IF NOT EXISTS created_at ON TABLE mcp_servers TYPE datetime",
        "DEFINE FIELD IF NOT EXISTS updated_at ON TABLE mcp_servers TYPE datetime",
        "DEFINE FIELD IF NOT EXISTS last_error ON TABLE mcp_servers TYPE option<string>",
        "DEFINE FIELD IF NOT EXISTS title ON TABLE reminders TYPE string",
        "DEFINE FIELD IF NOT EXISTS description ON TABLE reminders TYPE option<string>",
        "DEFINE FIELD IF NOT EXISTS trigger_time ON TABLE reminders TYPE datetime",
        "DEFINE FIELD IF NOT EXISTS recurrence_rule ON TABLE reminders TYPE option<string>",
        "DEFINE FIELD IF NOT EXISTS status ON TABLE reminders TYPE string",
        "DEFINE FIELD IF NOT EXISTS created_at ON TABLE reminders TYPE datetime",
        "DEFINE FIELD IF NOT EXISTS user_id ON TABLE reminders TYPE option<record<users>>",
        "DEFINE FIELD IF NOT EXISTS document ON TABLE memories TYPE string",
        "DEFINE FIELD IF NOT EXISTS embedded_text ON TABLE memories TYPE option<string>",
        "DEFINE FIELD IF NOT EXISTS embedding ON TABLE memories TYPE array<float>",
        "DEFINE FIELD IF NOT EXISTS user_id ON TABLE memories TYPE record<users>",
    ];
    for statement in SQL {
        db.query(*statement).await?.check()?;
    }
    Ok(())
}
