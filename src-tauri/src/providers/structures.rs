use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use surrealdb::types::SurrealValue;

#[derive(Clone, Copy, Serialize, Deserialize, SurrealValue)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    System,
    Assistant,
}
impl std::fmt::Display for Role {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Role::User => write!(f, "User"),
            Role::System => write!(f, "System"),
            Role::Assistant => write!(f, "Assistant"),
        }
    }
}

#[derive(Clone, Serialize, Deserialize, SurrealValue)]
pub struct ChatMessage {
    pub role: Role,
    pub content: String,
    #[serde(default)]
    pub turn_id: Option<String>,
}

/// Stream markers the backend sends live so the UI can render tool cards. They are display-only:
/// (opening tag, closing tag). Older chats still have them embedded in stored assistant messages.
const STREAM_MARKERS: &[(&str, &str)] = &[
    // New markers: exact closing tags are unambiguous for arbitrary nested JSON/text.
    ("[TOOL_CALL]", "[/TOOL_CALL]"),
    ("[TOOL_EXECUTING]", "[/TOOL_EXECUTING]"),
    ("[TOOL_RESULT]", "[/TOOL_RESULT]"),
    ("[FILE_GENERATED]", "[/FILE_GENERATED]"),
    ("[ROUTE]", "[/ROUTE]"),
    ("[STAGE]", "[/STAGE]"),
    // Legacy markers from existing conversations.
    ("[TOOL_CALL:", "}]"),
    ("[TOOL_EXECUTING:", "]"),
    ("[TOOL_RESULT:", "]\n"),
    ("[FILE_GENERATED:", "}]"),
    ("[ROUTE:", "}]"),
    ("[STAGE:", "}]"),
];

/// Makes free text safe inside a `[MARKER:{json}]` payload: the UI ends the payload at the first
/// `}]`, so those characters and newlines are replaced, and the text is capped.
pub fn sanitize_marker_text(text: &str, max_chars: usize) -> String {
    text.chars()
        .map(|c| if matches!(c, '}' | ']' | '\n' | '\r') { ' ' } else { c })
        .take(max_chars)
        .collect()
}

/// Removes `<think>...</think>` blocks (and an unterminated trailing `<think>...`).
pub fn strip_think(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("<think>") {
        out.push_str(&rest[..start]);
        let after = &rest[start + "<think>".len()..];
        match after.find("</think>") {
            Some(end) => rest = &after[end + "</think>".len()..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// What we keep of an assistant message in history: only the model's own words. Tool calls, tool
/// results, file markers, route markers and reasoning are dropped entirely.
pub fn clean_assistant_history(content: &str) -> String {
    let mut out = String::with_capacity(content.len());
    let mut rest = content;

    loop {
        let mut earliest: Option<(usize, &str, &str)> = None;
        for &(open, close) in STREAM_MARKERS {
            if let Some(i) = rest.find(open) {
                if earliest.map_or(true, |(best, _, _)| i < best) {
                    earliest = Some((i, open, close));
                }
            }
        }
        match earliest {
            None => {
                out.push_str(rest);
                break;
            }
            Some((i, open, close)) => {
                out.push_str(&rest[..i]);
                let after = &rest[i + open.len()..];
                match after.find(close) {
                    Some(j) => rest = &after[j + close.len()..],
                    // Unterminated marker (stream cut off): everything after it is marker payload.
                    None => break,
                }
            }
        }
    }

    let mut cleaned = strip_think(&out);
    while cleaned.contains("\n\n\n") {
        cleaned = cleaned.replace("\n\n\n", "\n\n");
    }
    cleaned.trim().to_string()
}

#[derive(Serialize, Deserialize)]
pub enum ModelType {
    OpenRouter,
    Ollama,
}

#[derive(Serialize, Deserialize)]
pub struct Conversation {
    pub id: Option<String>,
    pub updated: DateTime<Utc>,
    pub title: String,
    pub messages: Vec<ChatMessage>,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct Summary {
    pub id: String,
    pub title: String,
    pub updated: DateTime<Utc>,
}

impl ToString for ChatMessage {
    fn to_string(&self) -> String {
        format!("{} : {}", self.role, self.content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_clean_assistant_history_drops_all_tool_traffic() {
        let input = "\n[TOOL_CALL:{\"name\":\"web_search\",\"args\":{\"query\":\"brics\"}}]\n\n[TOOL_EXECUTING:web_search]\n\n[TOOL_RESULT:Source 1: Trade data]\n\nHere is the summary.";
        let cleaned = clean_assistant_history(input);
        assert_eq!(cleaned, "Here is the summary.");
    }

    #[test]
    fn test_clean_assistant_history_drops_file_and_route_markers() {
        let input = "[ROUTE:{\"route\":\"agent\",\"detail\":\"x\",\"confidence\":0.9}]\nDone, sir.\n[FILE_GENERATED:{\"name\":\"a.docx\",\"path\":\"/tmp/a.docx\"}]\n";
        assert_eq!(clean_assistant_history(input), "Done, sir.");
    }

    #[test]
    fn test_clean_assistant_history_handles_nested_json_with_new_delimiter() {
        let input = "[TOOL_CALL]{\"name\":\"x\",\"args\":{\"nested\":{\"k\":\"v\"}}}[/TOOL_CALL]\nAnswer";
        assert_eq!(clean_assistant_history(input), "Answer");
    }

    #[test]
    fn test_clean_assistant_history_handles_unterminated_marker() {
        let input = "Working on it.\n[TOOL_RESULT:partial output with no end";
        assert_eq!(clean_assistant_history(input), "Working on it.");
    }

    #[test]
    fn test_strip_think() {
        assert_eq!(strip_think("<think>hmm</think>Answer"), "Answer");
        assert_eq!(strip_think("Answer<think>never closed"), "Answer");
        assert_eq!(strip_think("no tags"), "no tags");
    }
}
