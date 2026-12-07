use crate::database::document_memory::{recall_memories, save_memory_snippet, AtlasVectorStore};
use crate::database::users_db::{self, Reminder, ReminderInput};
use crate::tools::remember::StringError;
use chrono::{DateTime, Utc};
use rig::tool::{Tool, ToolContext};
use serde::Deserialize;
use serde_json::Value;
use surrealdb::{engine::local::Db, types::RecordId, types::ToSql, Surreal};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct ManageReminderArgs {
    /// One of: create, list, search, update, delete.
    pub action: String,
    pub id: Option<String>,
    pub query: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    /// Required for create; optional for update. RFC3339 / ISO-8601 with timezone.
    pub trigger_time: Option<String>,
    /// Supported recurrence rules: daily, weekly, monthly, yearly, or "every N minutes/hours/days/weeks/months".
    pub recurrence_rule: Option<String>,
    /// Set true to clear an existing recurrence rule during update.
    #[serde(default)]
    pub clear_recurrence: bool,
}

pub struct ManageRemindersTool {
    pub db: Surreal<Db>,
    pub user_id: RecordId,
    pub vector_store: Option<AtlasVectorStore>,
}

impl ManageRemindersTool {
    fn scope(&self) -> String { format!("user:{}", self.user_id.to_sql()) }

    async fn index_reminder(&self, reminder: &Reminder) {
        if let Some(store) = self.vector_store.as_ref() {
            let content = reminder_memory(reminder);
            let scope = self.scope();
            if let Err(error) = save_memory_snippet(store, "reminder", &content, Some(&scope)).await {
                eprintln!("[atlas] reminder RAG indexing failed: {error}");
            }
        }
    }

    pub async fn run(&self, args: ManageReminderArgs) -> Result<String, StringError> {
        let action = args.action.trim().to_ascii_lowercase();
        match action.as_str() {
            "create" => {
                let title = args.title.filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| StringError("A reminder title is required for create.".into()))?;
                let time = parse_trigger(args.trigger_time.as_deref())?;
                let input = ReminderInput { title, description: args.description,
                    trigger_time: time, recurrence_rule: args.recurrence_rule };
                let row = users_db::create_reminder(&self.db, &self.user_id, input).await
                    .map_err(|e| StringError(e.to_string()))?;
                self.index_reminder(&row).await;
                serde_json::to_string(&row).map_err(|e| StringError(e.to_string()))
            }
            "list" => {
                let rows = users_db::list_reminders(&self.db, &self.user_id).await
                    .map_err(|e| StringError(e.to_string()))?;
                serialize_reminders(&rows)
            }
            "search" => {
                let query = args.query.as_deref().unwrap_or("").trim();
                if query.is_empty() { return Err(StringError("Provide a search query.".into())); }
                let all = users_db::list_reminders(&self.db, &self.user_id).await
                    .map_err(|e| StringError(e.to_string()))?;
                let scope = self.scope();
                let rag = if let Some(store) = self.vector_store.as_ref() {
                    recall_memories(store, query, 12, Some(&scope)).await
                } else { Vec::new() };
                let words: Vec<String> = query.split_whitespace().map(|w| w.to_ascii_lowercase())
                    .filter(|w| w.len() > 2).collect();
                let relevant: Vec<Reminder> = all.into_iter().filter(|reminder| {
                    let body = format!("{} {}", reminder.title, reminder.description.as_deref().unwrap_or("")).to_ascii_lowercase();
                    words.iter().any(|word| body.contains(word))
                        || rag.iter().any(|entry| entry.to_ascii_lowercase().contains(&reminder.title.to_ascii_lowercase()))
                }).take(20).collect();
                let active_titles: Vec<String> = relevant.iter().map(|r| r.title.to_ascii_lowercase()).collect();
                let active_rag: Vec<String> = rag.into_iter().filter(|entry| {
                    let lower = entry.to_ascii_lowercase();
                    active_titles.iter().any(|title| lower.contains(title))
                }).collect();
                let rag_context = if active_rag.is_empty() { String::new() } else {
                    format!("\nRAG context (historical index only; current reminder fields above are authoritative):\n{}", active_rag.join("\n"))
                };
                Ok(format!("{}{}", serialize_reminders(&relevant)?, rag_context))
            }
            "update" => {
                let id = args.id.as_deref().ok_or_else(|| StringError("Provide the reminder id to update. Search or list first if needed.".into()))?;
                let existing = users_db::find_reminder(&self.db, &self.user_id, id).await
                    .map_err(|e| StringError(e.to_string()))?
                    .ok_or_else(|| StringError("Reminder not found for this user.".into()))?;
                let time = match args.trigger_time.as_deref() { Some(value) => parse_trigger(Some(value))?, None => existing.trigger_time.clone() };
                let input = ReminderInput {
                    title: args.title.unwrap_or(existing.title),
                    description: args.description.or(existing.description),
                    trigger_time: time,
                    recurrence_rule: if args.clear_recurrence { None } else { args.recurrence_rule.or(existing.recurrence_rule) },
                };
                users_db::update_reminder(&self.db, &self.user_id, id, input).await
                    .map_err(|e| StringError(e.to_string()))?;
                let updated = users_db::find_reminder(&self.db, &self.user_id, id).await
                    .map_err(|e| StringError(e.to_string()))?
                    .ok_or_else(|| StringError("Reminder update was not visible after saving.".into()))?;
                self.index_reminder(&updated).await;
                Ok(format!("Updated reminder: {}", serde_json::to_string(&updated).unwrap_or_default()))
            }
            "delete" => {
                let id = args.id.as_deref().ok_or_else(|| StringError("Provide the reminder id to delete.".into()))?;
                users_db::find_reminder(&self.db, &self.user_id, id).await
                    .map_err(|e| StringError(e.to_string()))?
                    .ok_or_else(|| StringError("Reminder not found for this user.".into()))?;
                users_db::delete_reminder(&self.db, &self.user_id, id).await
                    .map_err(|e| StringError(e.to_string()))?;
                Ok("Reminder deleted.".to_string())
            }
            _ => Err(StringError("Unsupported action. Use create, list, search, update, or delete.".into())),
        }
    }
}

fn parse_trigger(value: Option<&str>) -> Result<DateTime<Utc>, StringError> {
    let value = value.ok_or_else(|| StringError("Provide trigger_time as RFC3339 / ISO-8601 with timezone.".into()))?;
    DateTime::parse_from_rfc3339(value).map(|t| t.with_timezone(&Utc))
        .map_err(|_| StringError("trigger_time must be an RFC3339 timestamp, for example 2026-11-27T09:00:00+05:30.".into()))
}

fn reminder_memory(reminder: &Reminder) -> String {
    format!("Reminder: {}. Description: {}. Trigger time: {}. Recurrence: {}. Status: {}.",
        reminder.title, reminder.description.as_deref().unwrap_or(""), reminder.trigger_time,
        reminder.recurrence_rule.as_deref().unwrap_or("none"), reminder.status)
}

fn serialize_reminders(rows: &[Reminder]) -> Result<String, StringError> {
    serde_json::to_string_pretty(rows).map_err(|e| StringError(e.to_string()))
}

impl Tool for ManageRemindersTool {
    const NAME: &'static str = "manage_reminders";
    type Args = ManageReminderArgs;
    type Output = String;
    type Error = StringError;

    async fn call(&self, _context: &mut ToolContext, args: Self::Args) -> Result<Self::Output, Self::Error> {
        self.run(args).await
    }

    fn description(&self) -> String {
        "Manage the signed-in user's personal reminders. Use action create to add a reminder, list to see all, search to retrieve semantically relevant reminders using the user's RAG memory index, update to modify a reminder (search/list first to obtain its id), and delete to remove one. Always use an RFC3339/ISO-8601 timestamp with timezone for trigger_time; recurrence supports daily, weekly, monthly, yearly, or every N minutes/hours/days/weeks/months. This tool only accesses the current user's reminders.".to_string()
    }

    fn parameters(&self) -> Value {
        serde_json::json!({
            "type":"object",
            "properties": {
                "action": {"type":"string", "enum":["create","list","search","update","delete"]},
                "id": {"type":"string", "description":"Reminder record id returned by list/search; required for update/delete."},
                "query": {"type":"string", "description":"Semantic or keyword query used with action search."},
                "title": {"type":"string", "description":"Reminder title; required for create, optional for update."},
                "description": {"type":"string", "description":"Optional detail shown in the notification."},
                "trigger_time": {"type":"string", "description":"RFC3339/ISO-8601 datetime with timezone, such as 2026-11-27T09:00:00+05:30."},
                "recurrence_rule": {"type":"string", "description":"Optional: daily, weekly, monthly, yearly, or every N minutes/hours/days/weeks/months."},
                "clear_recurrence": {"type":"boolean", "description":"For update, set true to remove the existing recurrence rule."}
            },
            "required":["action"]
        })
    }
}
