use crate::providers::structures::{ChatMessage, Conversation, Summary};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use surrealdb::types::{RecordId, SurrealValue, ToSql};

#[derive(Serialize, Deserialize, SurrealValue)]
pub struct ConversationDB {
    pub id: Option<RecordId>,
    #[serde(default)]
    pub(crate) user_id: Option<RecordId>,
    updated: DateTime<Utc>,
    title: String,
    messages: String,
}

#[derive(Debug, Serialize, Deserialize, SurrealValue)]
pub struct SummaryDB {
    pub id: RecordId,
    pub title: String,
    pub updated: DateTime<Utc>,
}

impl TryFrom<Conversation> for ConversationDB {
    type Error = anyhow::Error;

    fn try_from(value: Conversation) -> Result<Self, Self::Error> {
        Ok(Self {
            id: value.id.map(|x| RecordId::parse_simple(&x)).transpose()?,
            user_id: None,
            updated: value.updated,
            title: value.title,
            messages: serde_json::to_string(&value.messages)?,
        })
    }
}

impl From<ConversationDB> for Conversation {
    fn from(value: ConversationDB) -> Self {
        Self {
            id: value.id.map(|x| x.to_sql()),
            updated: value.updated,
            title: value.title,
            messages: serde_json::from_str(&value.messages).unwrap_or_default(),
        }
    }
}

impl From<SummaryDB> for Summary {
    fn from(value: SummaryDB) -> Self {
        Self {
            id: value.id.to_sql(),
            title: value.title,
            updated: value.updated,
        }
    }
}

