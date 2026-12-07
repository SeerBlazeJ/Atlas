//! Conversation context injected on every turn.
//!
//! Policy (for now): only the user's messages and the assistant's final replies are stored and
//! injected. Tool calls, tool output and web research are shown live in the UI but never enter
//! history. The same window feeds the routing model's `state` and the SLM's chat history.

use crate::providers::structures::{clean_assistant_history, ChatMessage, Role};
use rig::completion::Message;

/// Conservative chars-per-token estimate (code and logs tokenize worse than prose).
const CHARS_PER_TOKEN: usize = 3;

/// Tokens kept free below the context limit (tokenizer differences, special tokens).
const DECIDER_MARGIN_TOKENS: usize = 48;

/// Per-message cap for the router: routing needs the gist, not a whole earlier answer.
pub const DECIDER_MESSAGE_CHARS: usize = 300;

/// Below this many spare tokens the router gets no history at all (it still sees the request).
const MIN_HISTORY_TOKENS: usize = 40;

/// Conservative token estimate (3 chars/token overestimates English, so we under-fill).
pub fn estimate_tokens(text: &str) -> usize {
    (text.chars().count() + CHARS_PER_TOKEN - 1) / CHARS_PER_TOKEN
}

/// Optional hard cap on router history via `ATLAS_DECIDER_HISTORY_TOKENS`.
fn router_history_cap() -> Option<usize> {
    std::env::var("ATLAS_DECIDER_HISTORY_TOKENS")
        .ok()
        .and_then(|v| v.parse().ok())
}

/// Tokens available for the state: the model's context minus the question schema and a margin.
/// The server truncates a state that does not fit, without saying which end it drops, so the
/// state is sized to fit instead.
pub fn router_budget(context_tokens: usize, schema_tokens: usize) -> usize {
    context_tokens.saturating_sub(schema_tokens + DECIDER_MARGIN_TOKENS)
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut cut: String = text.chars().take(max_chars).collect();
    cut.push_str(" …[truncated]");
    cut
}

/// Newest turns that fit `budget_tokens`, oldest first. Assistant messages are scrubbed of any
/// legacy tool markers and `<think>` blocks; the window always starts on a user turn.
pub fn recent_turns(
    history: &[ChatMessage],
    budget_tokens: usize,
    per_message_chars: usize,
) -> Vec<(Role, String)> {
    let budget_chars = budget_tokens.saturating_mul(CHARS_PER_TOKEN);
    let mut used = 0usize;
    let mut picked: Vec<(Role, String)> = Vec::new();

    for msg in history.iter().rev() {
        let text = match msg.role {
            Role::System => continue,
            Role::User => msg.content.clone(),
            Role::Assistant => clean_assistant_history(&msg.content),
        };
        if text.trim().is_empty() {
            continue;
        }
        let text = truncate_chars(&text, per_message_chars);
        let len = text.chars().count();
        // Always keep the newest message, even if it alone exceeds the budget.
        if used + len > budget_chars && !picked.is_empty() {
            break;
        }
        used += len;
        picked.push((msg.role, text));
    }

    picked.reverse();
    while matches!(picked.first(), Some((Role::Assistant, _))) {
        picked.remove(0);
    }
    picked
}

pub fn to_rig_messages(turns: &[(Role, String)]) -> Vec<Message> {
    turns
        .iter()
        .filter_map(|(role, text)| match role {
            Role::User => Some(Message::user(text.clone())),
            Role::Assistant => Some(Message::assistant(text.clone())),
            Role::System => None,
        })
        .collect()
}

/// The `state` sent to the routing model, as a plain string (a JSON object would be re-sorted
/// alphabetically and put the history before the request). The request comes first, so if
/// anything were ever cut, it would be the oldest history.
pub fn router_state(turns: &[(Role, String)], message: &str, request_chars: usize) -> String {
    let request = truncate_chars(message.trim(), request_chars).replace('\n', " ");
    let mut out = format!("REQUEST: {request}");
    if !turns.is_empty() {
        out.push_str("\n\nEARLIER MESSAGES (oldest first):");
        for (role, text) in turns {
            let who = match role {
                Role::User => "User",
                Role::Assistant => "Assistant",
                Role::System => "System",
            };
            out.push_str(&format!("\n{who}: {}", text.replace('\n', " ")));
        }
    }
    out
}

/// Builds a router state that fits `budget_tokens`: the request first (at most 60% of the
/// budget), then as much recent history as still fits.
pub fn build_router_state(
    conversation: &[ChatMessage],
    message: &str,
    budget_tokens: usize,
) -> String {
    let budget_tokens = router_history_cap().map_or(budget_tokens, |cap| budget_tokens.min(cap));
    let budget_chars = budget_tokens.saturating_mul(CHARS_PER_TOKEN);
    let request_chars = (budget_chars * 6 / 10).max(200);
    let request_tokens = estimate_tokens(message).min(request_chars.div_ceil(CHARS_PER_TOKEN));
    let spare = budget_tokens.saturating_sub(request_tokens + 12);
    let mut turns = if spare < MIN_HISTORY_TOKENS {
        Vec::new()
    } else {
        recent_turns(conversation, spare, DECIDER_MESSAGE_CHARS)
    };
    let mut state = router_state(&turns, message, request_chars);

    // recent_turns counts message text only; the role labels add more. Measure the real state
    // and drop the oldest turns until it fits.
    while estimate_tokens(&state) > budget_tokens && !turns.is_empty() {
        turns.remove(0);
        while matches!(turns.first(), Some((Role::Assistant, _))) {
            turns.remove(0);
        }
        state = router_state(&turns, message, request_chars);
    }
    // Still too big: only the request is left, so shorten it.
    if estimate_tokens(&state) > budget_tokens {
        let chars = budget_tokens
            .saturating_mul(CHARS_PER_TOKEN)
            .saturating_sub(9 + 14 + CHARS_PER_TOKEN)
            .max(20);
        state = router_state(&[], message, chars);
    }
    state
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(role: Role, content: &str) -> ChatMessage {
        ChatMessage {
            role,
            content: content.to_string(),
            turn_id: None,
        }
    }

    #[test]
    fn keeps_newest_turns_within_budget_and_starts_on_user() {
        let history = vec![
            msg(Role::User, "first question"),
            msg(Role::Assistant, "first answer"),
            msg(Role::User, "second question"),
            msg(Role::Assistant, "second answer"),
        ];
        // Budget for roughly the last two messages only.
        let turns = recent_turns(&history, 12, 1000);
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[0].1, "second question");
        assert_eq!(turns[1].1, "second answer");
    }

    #[test]
    fn drops_a_leading_assistant_turn() {
        let history = vec![
            msg(Role::User, "q1"),
            msg(Role::Assistant, "a1 with some length"),
            msg(Role::User, "q2"),
        ];
        // Only room for a1 + q2 -> a1 is dropped because the window must start on a user turn.
        let turns = recent_turns(&history, 7, 1000);
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].1, "q2");
    }

    #[test]
    fn scrubs_legacy_tool_markers_from_assistant_turns() {
        let legacy = "\n[TOOL_CALL:{\"name\":\"web_search\",\"args\":{\"query\":\"x\"}}]\n\n[TOOL_EXECUTING:web_search]\n\n[TOOL_RESULT:Source 1: junk]\n\nThe answer is 42.";
        let history = vec![msg(Role::User, "q"), msg(Role::Assistant, legacy)];
        let turns = recent_turns(&history, 1000, 1000);
        assert_eq!(turns[1].1, "The answer is 42.");
    }

    #[test]
    fn router_state_puts_the_request_first() {
        let turns = vec![(Role::User, "hi".to_string()), (Role::Assistant, "hello".to_string())];
        let state = router_state(&turns, "open it", 500);
        assert!(state.starts_with("REQUEST: open it"));
        assert!(state.find("REQUEST").unwrap() < state.find("EARLIER").unwrap());
        assert!(state.contains("User: hi") && state.contains("Assistant: hello"));
    }

    #[test]
    fn router_state_always_fits_its_budget() {
        let mut convo = Vec::new();
        for i in 0..40 {
            convo.push(msg(Role::User, &format!("question number {i} about something fairly long indeed")));
            convo.push(msg(Role::Assistant, &"an answer that rambles on and on ".repeat(30)));
        }
        for budget in [60usize, 150, 400, 900] {
            let state = build_router_state(&convo, &"please list my downloads folder ".repeat(3), budget);
            assert!(
                estimate_tokens(&state) <= budget,
                "budget {budget}: state is {} tokens",
                estimate_tokens(&state)
            );
            assert!(state.starts_with("REQUEST: "));
        }
    }

    #[test]
    fn many_tiny_messages_still_fit() {
        let convo: Vec<ChatMessage> = (0..300)
            .map(|i| msg(if i % 2 == 0 { Role::User } else { Role::Assistant }, "hi"))
            .collect();
        let state = build_router_state(&convo, "list my downloads", 200);
        assert!(estimate_tokens(&state) <= 200, "{} tokens", estimate_tokens(&state));
        assert!(state.starts_with("REQUEST: list my downloads"));
    }

    #[test]
    fn tiny_budgets_drop_history_but_keep_the_request() {
        let convo = vec![msg(Role::User, "earlier"), msg(Role::Assistant, "reply")];
        let state = build_router_state(&convo, "what now", 30);
        assert!(state.contains("REQUEST: what now"));
        assert!(!state.contains("EARLIER"));
    }

    #[test]
    fn budget_subtracts_schema_and_margin() {
        assert_eq!(router_budget(1024, 300), 1024 - 300 - DECIDER_MARGIN_TOKENS);
        assert_eq!(router_budget(200, 300), 0);
    }
}
