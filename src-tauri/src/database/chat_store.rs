use super::structures::{ConversationDB, SummaryDB};
use crate::providers::structures::{Conversation, Summary};
use anyhow::Error;
use surrealdb::{
    engine::local::Db,
    types::{RecordId, ToSql},
    Surreal,
};

pub async fn create_chat_memory(db: &Surreal<Db>, data: Conversation, user_id: &RecordId) -> Result<String, Error> {
    let mut messages: ConversationDB = data.try_into()?;
    messages.user_id = Some(user_id.clone());
    let new_conv: Option<ConversationDB> = db.create("chats").content(messages).await?;
    let id = new_conv
        .and_then(|c| c.id)
        .map(|x| x.to_sql())
        .ok_or_else(|| Error::msg("Database created the chat without returning an ID"))?;
    Ok(id)
}

pub async fn update_chat_memory(db: &Surreal<Db>, data: Conversation, user_id: &RecordId) -> Result<(), Error> {
    let mut messages: ConversationDB = data.try_into()?;
    messages.user_id = Some(user_id.clone());
    let id = messages
        .id
        .as_ref()
        .ok_or(Error::msg("Could not resolve RecordID"))?;
    let _: Option<ConversationDB> = db.update(id).content(messages).await?;
    Ok(())
}

// pub async fn append_to_conv_mem

/// Accepts a raw RecordId string from the UI (optionally wrapped in quotes or `r"…"`).
fn parse_record_id(id: &str) -> Result<RecordId, Error> {
    let clean_id = id
        .trim()
        .trim_matches(&['"', '\'', '`'][..])
        .trim_start_matches("r\"");
    let clean_id = clean_id.trim_matches(&['"', '\'', '`'][..]);
    RecordId::parse_simple(clean_id).or_else(|_| RecordId::parse_simple(id))
}

pub async fn load_chat_memory(db: &Surreal<Db>, id: &str) -> Result<Conversation, Error> {
    let rid: RecordId = parse_record_id(id)?;
    let res: Option<ConversationDB> = db.select(rid).await?;
    if res.is_none() {
        return Err(Error::msg("No chat found for the given ID"));
    }
    let res = res.ok_or_else(|| Error::msg("No chat found for the given ID"))?;
    Ok(Conversation::from(res))
}

/// Permanently removes a conversation and any vector memories scoped to it
/// ("global" memories are shared and intentionally stay).
pub async fn delete_chat_memory(db: &Surreal<Db>, id: &str) -> Result<(), Error> {
    let rid: RecordId = parse_record_id(id)?;
    // The ERD models research queries and tool calls as children of a chat. Remove those
    // records explicitly because SurrealDB does not automatically cascade ordinary record
    // references when a chat is deleted.
    db.query("DELETE FROM tool_calls WHERE chat_id = $chat_id; DELETE FROM research_queries WHERE chat_id = $chat_id;")
        .bind(("chat_id", rid.clone()))
        .await?
        .check()?;
    let _: Option<ConversationDB> = db.delete(rid).await?;
    let _ = db
        .query("DELETE FROM documents WHERE conversation_id = $conv_id")
        .bind(("conv_id", id.to_string()))
        .await;
    Ok(())
}

/// Renames a conversation in place. The title is UI metadata, so the record's
/// `updated` timestamp is left untouched (renaming must not reorder the sidebar).
pub async fn rename_chat_memory(db: &Surreal<Db>, id: &str, title: &str, user_id: &RecordId) -> Result<(), Error> {
    let rid = parse_record_id(id)?;
    let mut response = db.query("UPDATE chats SET title = $title WHERE id = $id AND user_id = $user_id")
        .bind(("title", title.trim().to_string())).bind(("id", rid)).bind(("user_id", user_id.clone())).await?;
    response.check()?;
    Ok(())
}

pub async fn list_chats(db: &Surreal<Db>, user_id: &RecordId) -> Result<Vec<Summary>, Error> {
    let mut res = db
        .query(
            "SELECT id, title, updated FROM chats WHERE user_id = $user_id ORDER BY updated DESC",
        )
        .bind(("user_id", user_id.clone()))
        .await?;
    let chats: Vec<SummaryDB> = res.take(0)?;
    Ok(chats.into_iter().map(Summary::from).collect())
}


/// Load a chat only when it belongs to the authenticated account.
pub async fn load_chat_memory_for_user(db: &Surreal<Db>, id: &str, user_id: &RecordId) -> Result<Conversation, Error> {
    let rid = parse_record_id(id)?;
    let mut response = db.query("SELECT * FROM chats WHERE id = $id AND user_id = $user_id LIMIT 1")
        .bind(("id", rid)).bind(("user_id", user_id.clone())).await?;
    let rows: Vec<ConversationDB> = response.take(0)?;
    rows.into_iter().next().map(Conversation::from).ok_or_else(|| Error::msg("Chat not found or access denied"))
}
