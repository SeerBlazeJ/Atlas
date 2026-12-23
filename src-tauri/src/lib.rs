#![allow(non_snake_case)]
#![recursion_limit = "256"]
mod database;
mod document_templates;
mod providers;
mod reminders;
mod tools;
mod voice;

use chrono::Utc;
use database::chat_store::{
    create_chat_memory, delete_chat_memory, list_chats, rename_chat_memory, update_chat_memory,
};
use database::users_db::{self, AuthSessions, PublicAccount, AuthResult, Reminder, ReminderInput};
use database::document_memory::{build_vector_store, recall_memories, upload_text_file_to_memory};
use providers::ollama::{list_ollama_models, ollama_prompt_stream, set_chat_name};
use providers::openrouter::{list_openrouter_models, openrouter_prompt_stream};
use providers::settings::{discover_model_capabilities, ModelCapabilities, RuntimeSettings};
use providers::structures::*;
use std::process::Command;
use surrealdb::{
    engine::local::{Db, SurrealKv},
    types::ToSql,
    Surreal,
};
use tauri::ipc::Channel;
use tauri::Manager;
use voice::stt::{init_state, send_audio_chunk, start_stream, stop_stream};

fn atlas_db_path() -> std::path::PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Some(root) = std::env::var_os("LOCALAPPDATA") {
            return std::path::PathBuf::from(root).join("Atlas").join("AtlasDB");
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Some(root) = std::env::var_os("XDG_DATA_HOME") {
            return std::path::PathBuf::from(root).join("Atlas").join("AtlasDB");
        }
        if let Some(home) = std::env::var_os("HOME") {
            return std::path::PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("Atlas")
                .join("AtlasDB");
        }
    }
    std::path::PathBuf::from("AtlasDB")
}


/// Open only ordinary HTTP(S) links in the user's default browser. The URL is validated
/// before passing it to the platform opener; no shell interpolation is used.
#[tauri::command]
fn open_external_url(url: String) -> Result<(), String> {
    let parsed = reqwest::Url::parse(&url).map_err(|_| "Invalid link URL".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("Only HTTP and HTTPS links can be opened".to_string());
    }
    #[cfg(target_os = "linux")]
    let mut command = { let mut c = Command::new("xdg-open"); c.arg(parsed.as_str()); c };
    #[cfg(target_os = "macos")]
    let mut command = { let mut c = Command::new("open"); c.arg(parsed.as_str()); c };
    #[cfg(target_os = "windows")]
    let mut command = { let mut c = Command::new("rundll32"); c.args(["url.dll,FileProtocolHandler", parsed.as_str()]); c };
    command.spawn().map(|_| ()).map_err(|e| format!("Could not open link: {e}"))
}

/// Opens a generated file using system default application (xdg-open on Fedora).
#[tauri::command]
fn open_file_in_system(path: String) -> Result<(), String> {
    let requested = std::path::PathBuf::from(path);
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .map(std::path::PathBuf::from)
        .map_err(|_| "Could not determine the home directory".to_string())?;
    let docs = home.join("Documents");
    let canonical = requested
        .canonicalize()
        .map_err(|e| format!("Generated file does not exist: {e}"))?;
    let canonical_docs = docs.canonicalize().unwrap_or(docs);
    if !canonical.starts_with(&canonical_docs) {
        return Err("Only files inside ~/Documents can be opened from Atlas.".to_string());
    }
    #[cfg(target_os = "linux")]
    {
        let _ = Command::new("xdg-open")
            .arg(&canonical)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "windows")]
    {
        let _ = Command::new("explorer.exe")
            .arg(&canonical)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Used when starting a brand new conversation session.
#[tauri::command]
async fn new_chat(
    message: String,
    turn_id: String,
    on_event: Channel<String>,
    think: bool,
    runtime_settings: Option<RuntimeSettings>,
    model_details: (String, ModelType),
    session_token: String,
    sessions: tauri::State<'_, AuthSessions>,
    db: tauri::State<'_, Surreal<Db>>,
) -> Result<(String, String), String> {
    let principal = users_db::principal(&sessions, &session_token).map_err(|e| e.to_string())?;
    if principal.role != "user" && principal.role != "admin" { return Err("Account role cannot create chats".into()); }
    let user_id = principal.id.clone();
    let speech_enabled = users_db::speech_enabled(&db, &user_id).await.unwrap_or(true);
    let turn_id = normalize_turn_id(turn_id);
    // Create the chat before tool execution so first-turn audit and research rows have a real
    // parent chat reference instead of becoming orphaned NULL-chat records.
    let id = create_chat_memory(
        &db,
        Conversation {
            id: None,
            updated: Utc::now(),
            title: "New chat".to_string(),
            messages: vec![ChatMessage {
                role: Role::User,
                content: message.clone(),
                turn_id: None,
            }],
        },
        &user_id,
    )
    .await
    .map_err(|e| e.to_string())?;

    let user_role = principal.role.clone();
    let result = crate::database::tool_calls::with_user_id(Some(user_id.clone()),
        crate::database::tool_calls::with_user_role(user_role,
        crate::database::tool_calls::with_speech_enabled(speech_enabled,
            crate::database::tool_calls::with_turn_id(turn_id.clone(), run_llm(
                &Vec::new(), &message, on_event, think, runtime_settings.unwrap_or_default(),
                model_details, db.inner().clone(), Some(id.clone()),
            ))
        )
    )).await;

    let res = match result {
        Ok(response) => response,
        Err(error) => {
            let _ = delete_chat_memory(&db, &id).await;
            return Err(error);
        }
    };

    let history = vec![
        ChatMessage {
            role: Role::User,
            content: message,
            turn_id: None,
        },
        ChatMessage {
            role: Role::Assistant,
            content: res.clone(),
            turn_id: Some(turn_id),
        },
    ];
    let history_str: String = history
        .iter()
        .map(|entry| entry.to_string())
        .collect::<Vec<String>>()
        .join("\n");
    let title = set_chat_name(history_str)
        .await
        .unwrap_or_else(|_| "New chat".to_string());

    update_chat_memory(
        &db,
        Conversation {
            id: Some(id.clone()),
            updated: Utc::now(),
            title,
            messages: history,
        },
        &user_id,
    )
    .await
    .map_err(|e| e.to_string())?;

    Ok((id, res))
}

/// Used when continuing an existing conversation thread.
#[tauri::command]
async fn continue_conversation(
    id: String,
    message: String,
    turn_id: String,
    on_event: Channel<String>,
    think: bool,
    runtime_settings: Option<RuntimeSettings>,
    model_details: (String, ModelType),
    session_token: String,
    sessions: tauri::State<'_, AuthSessions>,
    db: tauri::State<'_, Surreal<Db>>,
) -> Result<String, String> {
    let principal = users_db::principal(&sessions, &session_token).map_err(|e| e.to_string())?;
    let user_id = principal.id.clone();
    let speech_enabled = users_db::speech_enabled(&db, &user_id).await.unwrap_or(true);
    let turn_id = normalize_turn_id(turn_id);
    let history = crate::database::chat_store::load_chat_memory_for_user(&db, &id, &user_id)
        .await.map_err(|x| x.to_string())?;

    let mut messages = history.messages;

    let user_role = principal.role.clone();
    let res = crate::database::tool_calls::with_user_id(Some(user_id.clone()),
        crate::database::tool_calls::with_user_role(user_role,
        crate::database::tool_calls::with_speech_enabled(speech_enabled,
            crate::database::tool_calls::with_turn_id(turn_id.clone(), run_llm(
                &messages, &message, on_event, think, runtime_settings.unwrap_or_default(),
                model_details, db.inner().clone(), Some(id.clone()),
            ))
        )
    )).await?;

    messages.push(ChatMessage {
        role: Role::User,
        content: message,
        turn_id: None,
    });
    messages.push(ChatMessage {
        role: Role::Assistant,
        content: res.clone(),
        turn_id: Some(turn_id),
    });

    update_chat_memory(
        &db,
        Conversation {
            id: history.id,
            updated: Utc::now(),
            title: history.title,
            messages,
        },
        &user_id,
    )
    .await
    .map_err(|x| x.to_string())?;

    Ok(res)
}

fn normalize_turn_id(value: String) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 128 {
        format!("turn-{}", Utc::now().timestamp_micros())
    } else {
        trimmed.to_string()
    }
}

/// Load a single chat's full history from DB by id.
#[tauri::command]
async fn load_chat_memory(
    id: String, session_token: String,
    sessions: tauri::State<'_, AuthSessions>, db: tauri::State<'_, Surreal<Db>>,
) -> Result<Conversation, String> {
    let principal = users_db::principal(&sessions, &session_token).map_err(|e| e.to_string())?;
    crate::database::chat_store::load_chat_memory_for_user(&db, &id, &principal.id)
        .await.map_err(|e| format!("Error loading chat: {e}"))
}

/// Loads persisted tool activity and research sources for the selected conversation.
#[tauri::command]
async fn load_chat_activity(
    id: String, session_token: String,
    sessions: tauri::State<'_, AuthSessions>, db: tauri::State<'_, Surreal<Db>>,
) -> Result<crate::database::tool_calls::ChatActivity, String> {
    let principal = users_db::principal(&sessions, &session_token).map_err(|e| e.to_string())?;
    crate::database::chat_store::load_chat_memory_for_user(&db, &id, &principal.id).await.map_err(|e| e.to_string())?;
    crate::database::tool_calls::load_chat_activity(&db, &id)
        .await
        .map_err(|e| format!("Error loading chat activity: {e}"))
}

/// Ingests a local file into vector memory for contextual RAG retrieval.
#[tauri::command]
async fn upload_file_memory(
    file_path: String,
    conversation_id: Option<String>, session_token: String,
    sessions: tauri::State<'_, AuthSessions>, db: tauri::State<'_, Surreal<Db>>,
) -> Result<String, String> {
    let principal = users_db::principal(&sessions, &session_token).map_err(|e| e.to_string())?;
    let vector_store =
        build_vector_store(&db).map_err(|e| format!("Failed to build vector store: {e}"))?;

    let scope = if let Some(chat_id) = conversation_id {
        crate::database::chat_store::load_chat_memory_for_user(&db, &chat_id, &principal.id).await.map_err(|e| e.to_string())?;
        chat_id
    } else { principal.id.to_sql() };
    upload_text_file_to_memory(&vector_store, &file_path, Some(&scope))
        .await
        .map_err(|e| format!("Error uploading file: {e}"))
}

/// Internal pipeline dispatcher for LLM generation tasks.
async fn run_llm(
    history: &[ChatMessage],
    message: &String,
    on_event: Channel<String>,
    think: bool,
    runtime_settings: RuntimeSettings,
    model_details: (String, ModelType),
    db: Surreal<Db>,
    conversation_id: Option<String>,
) -> Result<String, String> {
    let runtime_settings = runtime_settings.normalized();
    let answer = match model_details.1 {
        ModelType::Ollama => {
            ollama_prompt_stream(
                model_details.0,
                history,
                message,
                think,
                runtime_settings,
                db,
                on_event,
                conversation_id,
            )
            .await
        }
        ModelType::OpenRouter => {
            providers::stop::clear();
            let memories = match build_vector_store(&db) {
                Ok(vs) => recall_memories(&vs, message, 3, conversation_id.as_deref()).await,
                Err(_) => Vec::new(),
            };
            openrouter_prompt_stream(model_details.0, history, message, think, memories, on_event)
                .await
        }
    }?;
    // Stop pressed before the first token arrived: persist a visible marker so the turn
    // still reads correctly when the conversation is reloaded from the DB.
    let answer = if providers::stop::requested() && answer.trim().is_empty() {
        "*Generation stopped.*".to_string()
    } else {
        answer
    };
    providers::stop::clear();
    Ok(answer)
}

/// Discover model-specific capabilities from Ollama. The family fallback keeps older runtimes useful.
#[tauri::command]
async fn get_model_capabilities(model: String) -> ModelCapabilities {
    discover_model_capabilities(&model).await
}

/// Returns a list of conversation summaries containing IDs and titles.
#[tauri::command]
async fn load_chatlist(session_token: String, sessions: tauri::State<'_, AuthSessions>, db: tauri::State<'_, Surreal<Db>>) -> Result<Vec<Summary>, String> {
    let principal = users_db::principal(&sessions, &session_token).map_err(|e| e.to_string())?;
    list_chats(&db, &principal.id)
        .await
        .map_err(|e| format!("Error loading chats: {e}"))
}

/// Permanently deletes a conversation and any memories scoped to it.
#[tauri::command]
async fn delete_chat(id: String, session_token: String, sessions: tauri::State<'_, AuthSessions>, db: tauri::State<'_, Surreal<Db>>) -> Result<(), String> {
    let principal = users_db::principal(&sessions, &session_token).map_err(|e| e.to_string())?;
    crate::database::chat_store::load_chat_memory_for_user(&db, &id, &principal.id).await.map_err(|e| e.to_string())?;
    delete_chat_memory(&db, &id)
        .await
        .map_err(|e| format!("Error deleting chat: {e}"))
}

/// Renames a conversation in place.
#[tauri::command]
async fn rename_chat(
    id: String,
    title: String, session_token: String,
    sessions: tauri::State<'_, AuthSessions>, db: tauri::State<'_, Surreal<Db>>,
) -> Result<(), String> {
    let principal = users_db::principal(&sessions, &session_token).map_err(|e| e.to_string())?;
    crate::database::chat_store::load_chat_memory_for_user(&db, &id, &principal.id).await.map_err(|e| e.to_string())?;
    rename_chat_memory(&db, &id, &title, &principal.id)
        .await
        .map_err(|e| format!("Error renaming chat: {e}"))
}

#[tauri::command]
async fn auth_admin_exists(db: tauri::State<'_, Surreal<Db>>) -> Result<bool, String> {
    users_db::admin_exists(&db).await.map_err(|e| e.to_string())
}
#[tauri::command]
async fn auth_bootstrap_admin(username: String, password: String, db: tauri::State<'_, Surreal<Db>>) -> Result<(), String> {
    users_db::bootstrap_admin(&db, &username, &password).await.map_err(|e| e.to_string())
}
#[tauri::command]
async fn auth_signup(username: String, password: String, db: tauri::State<'_, Surreal<Db>>) -> Result<PublicAccount, String> {
    users_db::signup(&db, &username, &password).await.map_err(|e| e.to_string())
}
#[tauri::command]
async fn auth_login(username: String, password: String, sessions: tauri::State<'_, AuthSessions>, db: tauri::State<'_, Surreal<Db>>) -> Result<AuthResult, String> {
    users_db::login(&db, &sessions, &username, &password).await.map_err(|e| e.to_string())
}
#[tauri::command]
fn auth_logout(session_token: String, sessions: tauri::State<'_, AuthSessions>) { users_db::logout(&sessions, &session_token); }
#[tauri::command]
async fn user_update_preferences(session_token: String, preferences_json: String, sessions: tauri::State<'_, AuthSessions>, db: tauri::State<'_, Surreal<Db>>) -> Result<(), String> {
    let p = users_db::principal(&sessions, &session_token).map_err(|e| e.to_string())?;
    if p.role != "user" { return Err("Only user accounts can update user preferences".into()); }
    let parsed: serde_json::Value = serde_json::from_str(&preferences_json).map_err(|_| "Preferences must be valid JSON".to_string())?;
    if !parsed.is_object() { return Err("Preferences must be a JSON object".into()); }
    users_db::update_preferences(&db, &p.id, &preferences_json).await.map_err(|e| e.to_string())
}
#[tauri::command]
async fn user_list_reminders(session_token: String, sessions: tauri::State<'_, AuthSessions>, db: tauri::State<'_, Surreal<Db>>) -> Result<Vec<Reminder>, String> {
    let p = users_db::principal(&sessions, &session_token).map_err(|e| e.to_string())?;
    users_db::list_reminders(&db, &p.id).await.map_err(|e| e.to_string())
}
#[tauri::command]
async fn user_create_reminder(input: ReminderInput, session_token: String, sessions: tauri::State<'_, AuthSessions>, db: tauri::State<'_, Surreal<Db>>) -> Result<Reminder, String> {
    let p = users_db::principal(&sessions, &session_token).map_err(|e| e.to_string())?;
    users_db::create_reminder(&db, &p.id, input).await.map_err(|e| e.to_string())
}
#[tauri::command]
async fn user_update_reminder(id: String, input: ReminderInput, session_token: String, sessions: tauri::State<'_, AuthSessions>, db: tauri::State<'_, Surreal<Db>>) -> Result<(), String> {
    let p = users_db::principal(&sessions, &session_token).map_err(|e| e.to_string())?;
    users_db::update_reminder(&db, &p.id, &id, input).await.map_err(|e| e.to_string())
}
#[tauri::command]
async fn user_delete_reminder(id: String, session_token: String, sessions: tauri::State<'_, AuthSessions>, db: tauri::State<'_, Surreal<Db>>) -> Result<(), String> {
    let p = users_db::principal(&sessions, &session_token).map_err(|e| e.to_string())?;
    users_db::delete_reminder(&db, &p.id, &id).await.map_err(|e| e.to_string())
}
#[tauri::command]
async fn user_search_reminders(query: String, session_token: String, sessions: tauri::State<'_, AuthSessions>, db: tauri::State<'_, Surreal<Db>>) -> Result<serde_json::Value, String> {
    let p = users_db::principal(&sessions, &session_token).map_err(|e| e.to_string())?;
    let lower_query = query.trim().to_lowercase();
    if lower_query.is_empty() { return Err("Provide a search query".into()); }
    let words: Vec<String> = lower_query.split_whitespace().map(str::to_string).filter(|w| w.len() > 1).collect();
    let reminders = users_db::list_reminders(&db, &p.id).await.map_err(|e| e.to_string())?;
    let mut scored: Vec<(usize, Reminder)> = reminders.into_iter().filter_map(|reminder| {
        let text = format!("{} {}", reminder.title, reminder.description.as_deref().unwrap_or("")).to_lowercase();
        let score = words.iter().filter(|word| text.contains(word.as_str())).count();
        (score > 0 || text.contains(&lower_query)).then_some((score, reminder))
    }).collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    let matches: Vec<Reminder> = scored.into_iter().map(|(_, row)| row).collect();
    Ok(serde_json::json!({"reminders": matches}))
}
fn require_admin(sessions: &AuthSessions, token: &str) -> Result<users_db::Principal, String> {
    let p = users_db::principal(sessions, token).map_err(|e| e.to_string())?;
    if p.role != "admin" { return Err("Administrator access required".into()); }
    Ok(p)
}
#[tauri::command]
async fn admin_list_users(session_token: String, sessions: tauri::State<'_, AuthSessions>, db: tauri::State<'_, Surreal<Db>>) -> Result<Vec<PublicAccount>, String> {
    require_admin(&sessions, &session_token)?; users_db::list_users(&db).await.map_err(|e| e.to_string())
}
#[tauri::command]
async fn admin_set_user_suspended(id: String, suspended: bool, session_token: String, sessions: tauri::State<'_, AuthSessions>, db: tauri::State<'_, Surreal<Db>>) -> Result<(), String> {
    let admin = require_admin(&sessions, &session_token)?;
    users_db::set_user_suspended(&db, &id, suspended, &admin.id).await.map_err(|e| e.to_string())?;
    if suspended { users_db::revoke_user_sessions(&sessions, &id); }
    Ok(())
}
#[tauri::command]
async fn admin_list_tools(session_token: String, sessions: tauri::State<'_, AuthSessions>, db: tauri::State<'_, Surreal<Db>>) -> Result<Vec<crate::database::tool_calls::ToolRegistryItem>, String> {
    require_admin(&sessions, &session_token)?; crate::database::tool_calls::load_tool_registry(&db).await
}
#[tauri::command]
async fn admin_set_tool_access(name: String, is_enabled: bool, allowed_user_types: Vec<String>, session_token: String, sessions: tauri::State<'_, AuthSessions>, db: tauri::State<'_, Surreal<Db>>) -> Result<(), String> {
    let admin = require_admin(&sessions, &session_token)?;
    if allowed_user_types.iter().any(|r| !["user", "admin"].contains(&r.as_str())) { return Err("Unknown user role".into()); }
    crate::database::tool_calls::set_tool_access(&db, &name, is_enabled, allowed_user_types, &admin.id).await
}
#[tauri::command]
async fn admin_list_user_tool_access(user_id: String, session_token: String, sessions: tauri::State<'_, AuthSessions>, db: tauri::State<'_, Surreal<Db>>) -> Result<Vec<crate::database::tool_calls::UserToolPermission>, String> {
    require_admin(&sessions, &session_token)?;
    let user_id = surrealdb::types::RecordId::parse_simple(&user_id).map_err(|e| e.to_string())?;
    crate::database::tool_calls::load_user_tool_permissions(&db, &user_id).await
}
#[tauri::command]
async fn admin_set_user_tool_access(user_id: String, tool_name: String, allowed: Option<bool>, session_token: String, sessions: tauri::State<'_, AuthSessions>, db: tauri::State<'_, Surreal<Db>>) -> Result<(), String> {
    let admin = require_admin(&sessions, &session_token)?;
    // Only user accounts can receive per-user overrides through the UI.
    let user_rid = surrealdb::types::RecordId::parse_simple(&user_id).map_err(|e| e.to_string())?;
    let mut q = db.query("SELECT id FROM users WHERE id = $id LIMIT 1").bind(("id", user_rid.clone())).await.map_err(|e| e.to_string())?;
    let found: Vec<serde_json::Value> = q.take(0).map_err(|e| e.to_string())?;
    if found.is_empty() { return Err("User account was not found".into()); }
    crate::database::tool_calls::set_user_tool_access(&db, &user_rid, &tool_name, allowed, &admin.id).await
}
#[tauri::command]
async fn admin_list_mcp_servers(session_token: String, sessions: tauri::State<'_, AuthSessions>, db: tauri::State<'_, Surreal<Db>>) -> Result<Vec<crate::tools::mcp::McpServerView>, String> {
    require_admin(&sessions, &session_token)?;
    crate::tools::mcp::list_servers(&db).await
}
#[tauri::command]
async fn admin_save_mcp_server(input: crate::tools::mcp::McpServerInput, session_token: String, sessions: tauri::State<'_, AuthSessions>, db: tauri::State<'_, Surreal<Db>>) -> Result<crate::tools::mcp::McpServerView, String> {
    require_admin(&sessions, &session_token)?;
    crate::tools::mcp::save_server(&db, input).await
}
#[tauri::command]
async fn admin_delete_mcp_server(id: String, session_token: String, sessions: tauri::State<'_, AuthSessions>, db: tauri::State<'_, Surreal<Db>>) -> Result<(), String> {
    require_admin(&sessions, &session_token)?;
    crate::tools::mcp::delete_server(&db, &id).await
}
#[tauri::command]
async fn admin_test_mcp_server(id: String, session_token: String, sessions: tauri::State<'_, AuthSessions>, db: tauri::State<'_, Surreal<Db>>) -> Result<crate::tools::mcp::McpTestResult, String> {
    require_admin(&sessions, &session_token)?;
    crate::tools::mcp::test_server(&db, &id).await
}

#[tauri::command]
async fn admin_system_logs(session_token: String, sessions: tauri::State<'_, AuthSessions>, db: tauri::State<'_, Surreal<Db>>) -> Result<serde_json::Value, String> {
    let admin = require_admin(&sessions, &session_token)?;
    db.query("UPDATE tool_calls SET reviewed_by = $admin WHERE reviewed_by IS NONE; UPDATE research_queries SET reviewed_by = $admin WHERE reviewed_by IS NONE;")
        .bind(("admin", admin.id.clone())).await.map_err(|e| e.to_string())?.check().map_err(|e| e.to_string())?;
    let mut q = db.query("SELECT * FROM tool_calls ORDER BY called_at DESC LIMIT 250 FETCH tool_id, user_id, chat_id").await.map_err(|e| e.to_string())?;
    let calls: Vec<serde_json::Value> = q.take(0).map_err(|e| e.to_string())?;
    let mut r = db.query("SELECT * FROM research_queries ORDER BY timestamp DESC LIMIT 250 FETCH chat_id, chat_id.user_id").await.map_err(|e| e.to_string())?;
    let research: Vec<serde_json::Value> = r.take(0).map_err(|e| e.to_string())?;
    Ok(serde_json::json!({"tool_calls": calls, "research_queries": research}))
}

/// The Composer's stop button: wakes and drops the active model HTTP stream immediately.
/// The partial answer produced so far is kept and still saved to history by the running command.
#[tauri::command]
fn stop_generation() {
    providers::stop::request();
}

/// Lists all available local and remote models.
#[tauri::command]
async fn list_models() -> Vec<(String, ModelType)> {
    let mut ls: Vec<(String, ModelType)> = list_ollama_models()
        .await
        .into_iter()
        .map(|x| (x, ModelType::Ollama))
        .collect();
    if std::env::var("OPENROUTER_API_KEY")
        .ok()
        .filter(|k| !k.trim().is_empty())
        .is_some()
    {
        ls.extend(
            list_openrouter_models()
                .await
                .into_iter()
                .map(|x| (x, ModelType::OpenRouter)),
        );
    }
    ls
}

/// Track only services Atlas itself started; never kill an Ollama installation the user already had running.
static STARTED_OLLAMA: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn service_is_active(name: &str) -> bool {
    Command::new("systemctl")
        .args(["is-active", "--quiet", name])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn start_local_services() {
    #[cfg(target_os = "linux")]
    {
        if !service_is_active("ollama")
            && Command::new("systemctl")
                .args(["start", "ollama"])
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        {
            STARTED_OLLAMA.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }
    #[cfg(target_os = "windows")]
    {
        let active = |name: &str| {
            Command::new("sc")
                .args(["query", name])
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).contains("RUNNING"))
                .unwrap_or(false)
        };
        if !active("ollama")
            && Command::new("net")
                .args(["start", "ollama"])
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        {
            STARTED_OLLAMA.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }
}

fn stop_ollama() {
    #[cfg(target_os = "windows")]
    {
        if STARTED_OLLAMA.load(std::sync::atomic::Ordering::SeqCst) {
            let _ = Command::new("net").args(["stop", "ollama"]).output();
        }
    }
    #[cfg(target_os = "linux")]
    {
        if STARTED_OLLAMA.load(std::sync::atomic::Ordering::SeqCst) {
            let _ = Command::new("systemctl").args(["stop", "ollama"]).output();
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Load project-level settings before starting Ollama or constructing any RAG clients.
    // In `tauri dev`, Cargo commonly runs from `src-tauri/`, while `.env` lives one level up.
    let _ = dotenvy::from_path("../.env").or_else(|_| dotenvy::dotenv().map(|_| ()));
    start_local_services();

    tauri::Builder::default()
        .on_permission_request(|_webview, permission| match permission {
            tauri::webview::PermissionKind::Microphone => tauri::webview::PermissionResponse::Allow,
            _ => tauri::webview::PermissionResponse::Default,
        })
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .setup(|app| {
            tauri::async_runtime::block_on(async {
                let db_path = atlas_db_path();
                if let Some(parent) = db_path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let db = Surreal::new::<SurrealKv>(db_path.to_string_lossy().to_string())
                    .await
                    .expect("Failed to create DB connection");
                db.use_ns("Atlas")
                    .use_db("main")
                    .await
                    .expect("Failed to select namespace/db");
                crate::database::schema::ensure_schema(&db)
                    .await
                    .expect("Failed to apply Atlas database schema");
                if let Err(error) = crate::database::tool_calls::register_builtin_tool_catalog(&db).await {
                    eprintln!("[atlas] could not seed the built-in tool registry: {error}");
                }
                app.manage(db.clone());
                app.manage(AuthSessions::default());
                app.manage(init_state());
                crate::reminders::start_scheduler(app.handle().clone(), db);
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            auth_admin_exists, auth_bootstrap_admin, auth_signup, auth_login, auth_logout,
            user_update_preferences, user_list_reminders, user_create_reminder, user_update_reminder, user_delete_reminder, user_search_reminders,
            admin_list_users, admin_set_user_suspended, admin_list_tools, admin_set_tool_access,
            admin_list_user_tool_access, admin_set_user_tool_access,
            admin_list_mcp_servers, admin_save_mcp_server, admin_delete_mcp_server, admin_test_mcp_server,
            admin_system_logs,
            new_chat,
            continue_conversation,
            list_models,
            get_model_capabilities,
            load_chatlist,
            load_chat_memory,
            load_chat_activity,
            delete_chat,
            rename_chat,
            stop_generation,
            upload_file_memory,
            send_audio_chunk,
            start_stream,
            stop_stream,
            open_file_in_system,
            open_external_url
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|_app_handle, event| {
            if let tauri::RunEvent::Exit = event {
                stop_ollama();
            }
        });
}
