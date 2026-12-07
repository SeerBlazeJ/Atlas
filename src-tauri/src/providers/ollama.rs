use crate::database::document_memory::{
    build_vector_store, format_recall, recall_memories, save_memory_snippet,
};
use crate::database::tool_calls::{record_research_query, record_tool_call};
use crate::providers::direct::{self, DirectCall, Presented};
use crate::providers::history;
use crate::providers::pipeline;
use crate::providers::router::{self, Plan};
use crate::providers::settings::{discover_model_capabilities, ModelCapabilities, RuntimeSettings};
use crate::providers::structures::*;
use crate::tools::command_exec::{ExecuteCommandTool, GetCommandHelpTool};
use crate::tools::file_ops::{FindFilesTool, ListDirTool, ReadFileTool, WriteFileTool};
use crate::tools::python_exec::ExecutePythonTool;
use crate::tools::remember::RememberTool;
use crate::tools::reminders::ManageRemindersTool;
use crate::tools::*;
use crate::voice::tts::VoiceModule;
use anyhow::Result;
use futures::StreamExt;
use rig::agent::MultiTurnStreamItem;
use rig::client::{AgentClientExt, Nothing};
use rig::completion::Prompt;
use rig::providers::ollama;
use rig::tool::ToolSet;
use rig::embeddings::{Embedding, EmbeddingModel, EmbeddingsBuilder, ToolSchema};
use rig::vector_store::in_memory_store::InMemoryVectorStore;
use rig::streaming::{StreamedAssistantContent, StreamedUserContent, StreamingChat};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::fs;
use surrealdb::engine::local::Db;
use surrealdb::Surreal;
use tauri::ipc::Channel;

/// Bounds the SLM's KV cache (RAM) and is the budget the history window is sized against.
pub(crate) fn slm_num_ctx() -> u32 {
    std::env::var("ATLAS_SLM_NUM_CTX")
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
        .map(|v| v.clamp(2048, 32768))
        .unwrap_or(8192)
}

fn slm_history_tokens(num_ctx: u32) -> usize {
    // Keep enough room for the current prompt, tool schemas and output. On 4k/8k models,
    // sending a full multi-thousand-token chat history is a common source of silent context loss.
    ((num_ctx as usize) * 40 / 100).clamp(900, 3500)
}
const SLM_HISTORY_MESSAGE_CHARS: usize = 6000;
fn ollama_base_url() -> String {
    let host =
        std::env::var("OLLAMA_HOST").unwrap_or_else(|_| "http://127.0.0.1:11434".to_string());
    if host.starts_with("http://") || host.starts_with("https://") {
        host.trim_end_matches('/').to_string()
    } else {
        format!("http://{}", host.trim_end_matches('/'))
    }
}

static SLM_TURN_LOCK: std::sync::OnceLock<tokio::sync::Mutex<()>> = std::sync::OnceLock::new();
static LAST_SLM_MODEL: std::sync::OnceLock<tokio::sync::Mutex<Option<String>>> =
    std::sync::OnceLock::new();

async fn prepare_slm_model(model_id: &str) {
    let last = LAST_SLM_MODEL.get_or_init(|| tokio::sync::Mutex::new(None));
    let mut previous = last.lock().await;
    if previous.as_deref().is_some_and(|m| m != model_id) {
        unload_ollama_model(previous.as_deref().unwrap()).await;
    }
    *previous = Some(model_id.to_string());
}

async fn unload_ollama_model(model_id: &str) {
    let _ = reqwest::Client::new()
        .post(format!("{}/api/generate", ollama_base_url()))
        .timeout(std::time::Duration::from_secs(5))
        .json(&serde_json::json!({
            "model": model_id,
            "prompt": "",
            "keep_alive": 0
        }))
        .send()
        .await;
}

fn build_ollama_client() -> Result<ollama::Client, String> {
    ollama::Client::builder()
        .api_key(Nothing)
        .base_url(ollama_base_url())
        .build()
        .map_err(|e| format!("Failed to create Ollama client: {e}"))
}

/// Web results handed to the SLM for the answer; sized for the configurable local context.
const SEARCH_CONTEXT_CHARS: usize = 12_000;

const PERSONA: &str = r#"You are Atlas, a calm, precise AI assistant on the user's Linux device. Address the user as "sir"; dry wit is welcome, padding is not."#;

const CHAT_RULES: &str = r#"Guidelines:
- Answer directly, in Markdown, leading with the answer.
- You have no tools in this reply: never claim to have run a command, opened a file, searched the web or saved anything. If the request needs system access, say plainly that you cannot do it in this reply.
- If you are unsure, or the topic may have changed recently, say so and suggest a web search instead of guessing."#;

const SEARCH_RULES: &str = r#"Guidelines:
- You were given fresh web search results. Base your answer only on them and cite sources by title or URL.
- Answer about exactly the name, version or item the user asked for, even if the results mention others.
- If the results do not answer the question, say so plainly instead of filling the gap.
- If known facts about the user are listed (their pet, their setup), use them to make the answer specific to them.
- Be concise; use Markdown."#;

/// The agent's system prompt is compiled in: it used to be read from a relative path, which only
/// resolved when the process was started from `src-tauri/` and otherwise silently fell back to a
/// generic preamble. Set `ATLAS_PROMPT_FILE` to iterate on the prompt without rebuilding.
const EMBEDDED_AGENT_PROMPT: &str = include_str!("../../prompts/system_base.md");

fn load_system_prompt(_think: bool) -> String {
    let base = std::env::var("ATLAS_PROMPT_FILE")
        .ok()
        .and_then(|path| fs::read_to_string(path).ok())
        .unwrap_or_else(|| EMBEDDED_AGENT_PROMPT.to_string());
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| "~".to_string());
    let today = chrono::Local::now().format("%A, %B %d, %Y");
    format!(
        "{base}\n\nToday is {today}. Home directory: {home}. Documents folder: {home}/Documents."
    )
}

/// Uses a lightweight background Rig Agent turn to analyze if a conversation contains persistent insights worth saving.
pub async fn evaluate_and_persist_insights(
    ollama_client: &ollama::Client,
    model_id: &str,
    user_prompt: &str,
    assistant_response: &str,
    db: Surreal<Db>,
    conversation_id: &str,
) {
    if std::env::var("ATLAS_AUTO_MEMORY").ok().as_deref() != Some("1") {
        return;
    }

    let eval_prompt = format!(
        "Analyze this user-assistant conversation turn.\n\
        Determine if the user shared any permanent personal facts, preferences, project specifics, or explicit instructions worth remembering for future sessions.\n\
        Ignore generic questions, standard coding assistance, or temporary queries.\n\n\
        If there are NO permanent facts or preferences, reply ONLY with 'NONE'.\n\
        If there ARE worth-saving insights, output each insight as a bullet point starting with '- '.\n\n\
        User: {}\n\
        Assistant: {}",
        user_prompt, assistant_response
    );

    let eval_agent = ollama_client
        .agent(model_id)
        .preamble("You are a conversation memory extraction module. Extract only persistent user facts, preferences, or project details. Output 'NONE' if no relevant facts exist that can be stored in the long-term.")
        .additional_params(serde_json::json!({ "think": false, "num_predict": 1024 }))
        .build();

    if let Ok(response) = eval_agent.prompt(eval_prompt).await {
        let trimmed_resp = response.trim();
        let facts: Vec<String> = if trimmed_resp.eq_ignore_ascii_case("NONE") {
            Vec::new()
        } else {
            trimmed_resp
                .lines()
                .filter_map(|line| {
                    let line = line.trim();
                    let fact = line.strip_prefix('-').or_else(|| line.strip_prefix('*'))?;
                    let fact = fact.trim();
                    (!fact.is_empty() && !fact.eq_ignore_ascii_case("NONE"))
                        .then(|| fact.to_string())
                })
                .collect()
        };
        if let Ok(vector_store) = build_vector_store(&db) {
            for fact in facts {
                let _ = save_memory_snippet(
                    &vector_store,
                    "auto_extracted_insight",
                    &fact,
                    Some(conversation_id),
                )
                .await;
            }
        }
    }
}

/// How many remembered facts are offered to a prompt. Kept small: each is injected verbatim.
const MEMORY_RECALL_N: usize = 3;

/// Best-effort semantic recall for `query`; empty if the store or embedding model is unavailable.
fn memory_lookup_likely_useful(query: &str) -> bool {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = format!(" {} ", trimmed.to_ascii_lowercase());
    const PERSONAL_MARKERS: &[&str] = &[
        " my ",
        " mine ",
        " our ",
        " ours ",
        " previous ",
        " earlier ",
        " remember ",
        " that ",
        " those ",
        " my setup ",
        " my project ",
        " my dog ",
        " the same ",
    ];
    if PERSONAL_MARKERS.iter().any(|m| lower.contains(m)) {
        return true;
    }
    // Named entities are common anchors for explicit memories (e.g. "What breed is Rex?").
    // Users sometimes type names in lowercase, so the vector lookup is still allowed for short
    // queries; a lexical overlap filter below prevents unrelated memories from being injected.
    let words: Vec<&str> = trimmed.split_whitespace().collect();
    if words.len() <= 6 {
        return true;
    }
    words.iter().skip(1).any(|word| {
        word.chars()
            .next()
            .map(|c| c.is_uppercase())
            .unwrap_or(false)
    })
}

fn memory_terms(text: &str) -> std::collections::HashSet<String> {
    const STOP: &[&str] = &[
        "the", "a", "an", "and", "or", "but", "for", "to", "of", "in", "on", "at", "is", "are",
        "was", "were", "be", "been", "being", "do", "does", "did", "how", "what", "which", "who",
        "whom", "why", "when", "where", "can", "could", "would", "should", "will", "shall", "it",
        "this", "that", "these", "those", "me", "you", "your", "my", "our", "their", "his", "her",
        "them", "we", "i", "he", "she",
    ];
    text.split(|c: char| !c.is_alphanumeric())
        .map(|w| w.to_ascii_lowercase())
        .filter(|w| w.len() >= 3 && !STOP.contains(&w.as_str()))
        .collect()
}

fn filter_memory_recall(query: &str, snippets: Vec<String>) -> Vec<String> {
    if snippets.is_empty() {
        return snippets;
    }
    let terms = memory_terms(query);
    if terms.is_empty() {
        return Vec::new();
    }
    snippets
        .into_iter()
        .filter(|memory| {
            let lower = memory.to_ascii_lowercase();
            terms.iter().any(|term| lower.contains(term))
        })
        .take(MEMORY_RECALL_N)
        .collect()
}

async fn recall(db: &Surreal<Db>, query: &str, conversation_id: Option<&str>) -> Vec<String> {
    if !memory_lookup_likely_useful(query) {
        return Vec::new();
    }
    match build_vector_store(db) {
        Ok(vs) => {
            let snippets = recall_memories(&vs, query, MEMORY_RECALL_N, conversation_id).await;
            filter_memory_recall(query, snippets)
        }
        Err(_) => Vec::new(),
    }
}

/// Prepends recalled facts (if any) to `preamble`.
fn with_memories(preamble: String, memories: &[String]) -> String {
    match format_recall(memories) {
        Some(block) => format!("{block}\n\n{preamble}"),
        None => preamble,
    }
}

async fn with_recall(
    preamble: String,
    db: &Surreal<Db>,
    query: &str,
    conversation_id: Option<&str>,
) -> String {
    let memories = recall(db, query, conversation_id).await;
    with_memories(preamble, &memories)
}

/// Keeps the first non-empty line of the rewriter's output, minus list/quote decoration.
fn clean_query(text: &str) -> Option<String> {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty())?;
    let line = line.trim_start_matches(|c: char| c == '-' || c == '*' || c.is_whitespace());
    let line = line
        .strip_prefix("Query:")
        .or_else(|| line.strip_prefix("query:"))
        .unwrap_or(line);
    let line = line
        .trim()
        .trim_matches(|c: char| c == '"' || c == '\'' || c == '`' || c == '*')
        .trim();
    if line.is_empty() || line.chars().count() > 160 {
        None
    } else {
        Some(line.to_string())
    }
}

/// The routing model chose "search" but cannot write text, and the raw message is often not a
/// usable query ("and the previous version?", "is pedigree good for rex"). One short SLM call
/// resolves such references from the conversation and remembered facts. Falls back to the
/// user's own words.
async fn rewrite_query(
    client: &ollama::Client,
    model_id: &str,
    message: &str,
    turns: &[(Role, String)],
    memories: &[String],
    fallback: &str,
    settings: &RuntimeSettings,
    capabilities: &ModelCapabilities,
) -> String {
    let today = chrono::Local::now().format("%B %d, %Y").to_string();
    let facts = if memories.is_empty() {
        String::new()
    } else {
        let list: Vec<String> = memories.iter().map(|m| format!("- {m}")).collect();
        format!("Known facts about the user:\n{}\n\n", list.join("\n"))
    };
    let conversation = if turns.is_empty() {
        "(none)".to_string()
    } else {
        pipeline::turns_text(turns)
    };
    let prompt = format!(
        "Today is {today}.\n\n{facts}Conversation so far:\n{conversation}\n\nLatest request: {message}\n\n\
         Write ONE web search query (at most 12 words) that fully specifies what to look up. \
         Resolve words like 'it', 'that', 'previous', 'next' and 'my dog' from the conversation and the known facts \
         (for example, add the breed of the user's dog). Keep exact names, versions and years. Reply with the query only."
    );
    match pipeline::worker(
        client,
        model_id,
        "You write precise web search queries. You output only the query.",
        prompt,
        40,
        settings,
        capabilities,
        false,
    )
    .await
    {
        Ok(text) => clean_query(&text).unwrap_or_else(|| fallback.to_string()),
        Err(_) => fallback.to_string(),
    }
}

fn is_compound_request(message: &str) -> bool {
    let m = message.to_ascii_lowercase();
    let action_markers = [
        " then ",
        " and ",
        " after ",
        " before ",
        "research",
        "look up",
        "create a",
        "save as",
        "run the",
        "execute the",
        "write a",
        "generate a",
    ];
    action_markers.iter().any(|marker| m.contains(marker))
}

fn agent_max_turns(settings: &RuntimeSettings) -> usize {
    settings.clone().normalized().agent_max_turns as usize
}

fn slm_params(settings: &RuntimeSettings, caps: &ModelCapabilities) -> Value {
    settings.ollama_params(caps)
}

static TOOL_TRACE_SEQUENCE: AtomicU64 = AtomicU64::new(1);

pub(crate) fn send_tool_start(channel: &Channel<String>, name: &str, args: &Value) -> String {
    let id = format!(
        "atlas-{}-{}",
        std::process::id(),
        TOOL_TRACE_SEQUENCE.fetch_add(1, Ordering::Relaxed)
    );
    let _ = channel.send(format!(
        "\n[TOOL_CALL]{}[/TOOL_CALL]\n",
        json!({ "id": id, "name": name, "args": args })
    ));
    let _ = channel.send(format!(
        "\n[TOOL_EXECUTING]{}[/TOOL_EXECUTING]\n",
        json!({ "id": id, "name": name })
    ));
    id
}

/// Correlated result marker for multi-turn Rig tool calls. The legacy helper above remains for
/// direct/pipeline operations that do not have a Rig call identifier.
pub(crate) fn send_correlated_tool_result(channel: &Channel<String>, call_id: &str, text: &str) {
    let payload = json!({ "id": call_id, "result": text.trim() });
    let _ = channel.send(format!("\n[TOOL_RESULT]{}[/TOOL_RESULT]\n", payload));
}

pub(crate) fn speak(voice: &mut Option<VoiceModule>, text: &str) {
    if let Some(vm) = voice.as_mut() {
        vm.push_text(text);
        vm.flush();
    }
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct AgentTaskPlan {
    goal: String,
    steps: Vec<AgentTaskStep>,
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct AgentTaskStep {
    objective: String,
    capability: String,
    success_check: String,
}

fn validate_agent_task_plan(candidate: &str) -> Option<AgentTaskPlan> {
    let mut plan = serde_json::from_str::<AgentTaskPlan>(candidate).ok()?;
    plan.goal = plan.goal.trim().chars().take(500).collect();
    plan.steps
        .retain(|step| !step.objective.trim().is_empty() && !step.success_check.trim().is_empty());
    for step in &mut plan.steps {
        step.objective = step.objective.trim().chars().take(500).collect();
        step.success_check = step.success_check.trim().chars().take(300).collect();
        step.capability = step.capability.trim().to_ascii_lowercase();
    }
    let valid = [
        "chat",
        "research",
        "read_file",
        "write_file",
        "system",
        "code",
        "document",
        "memory",
    ];
    if plan.goal.is_empty()
        || plan.steps.is_empty()
        || plan.steps.len() > 8
        || !plan
            .steps
            .iter()
            .all(|step| valid.contains(&step.capability.as_str()))
    {
        return None;
    }
    Some(plan)
}

/// Hybrid planner: a short model call structures compound work, while the Rust route and
/// existing tool runner execute it. The plan is ephemeral for this turn (no task-state table).
async fn plan_agent_task(
    client: &ollama::Client,
    model_id: &str,
    message: &str,
    turns: &[(Role, String)],
    settings: &RuntimeSettings,
    capabilities: &ModelCapabilities,
) -> Option<String> {
    let history_text = pipeline::turns_text(turns);
    let prompt = format!(
        "Return strict JSON only: {{\"goal\": string, \"steps\": [{{\"objective\": string, \"capability\": string, \"success_check\": string}}]}}.\n\
         Build a minimal ordered plan for this user request. Use 1–8 steps. Capability must be one of: chat, research, read_file, write_file, system, code, document, memory.\n\
         Do not include shell commands or executable code. Include only steps necessary for the request.\n\
         Recent conversation:\n{history_text}\n\
         User request: {message}"
    );
    for _ in 0..2 {
        let Ok(candidate) = pipeline::worker(
            client, model_id,
            "You are Atlas's task planner. Output valid JSON matching the exact requested shape. No Markdown fences or extra text.",
            prompt.clone(), 500, settings, capabilities, true,
        ).await else { continue; };
        if let Some(plan) = validate_agent_task_plan(&candidate) {
            let json_text = serde_json::to_string_pretty(&plan).ok()?;
            return Some(format!(
                "\n\nEXECUTION PLAN (must be followed in order):\n{json_text}\n\nExecution contract:\n- Work through each step in order; do not silently skip a step.\n- Use tools for actions and use their actual results as evidence.\n- If a prerequisite fails, explain the blocker and do not claim later steps succeeded.\n- Before finishing, check every success_check against tool results.\n- Never claim that a file or system change succeeded unless a tool result confirms it."
            ));
        }
    }
    None
}

/// Fast path: the routing model already chose the tool and its arguments. Run it, show the
/// tool card live, and reply with the formatted output. No LLM is loaded.
async fn run_direct(
    call: DirectCall,
    db: &Surreal<Db>,
    conversation_id: Option<&str>,
    channel: &Channel<String>,
    voice: &mut Option<VoiceModule>,
) -> String {
    let tool_name = call.tool_name();
    let tool_args = call.args_json();
    let trace_id = send_tool_start(channel, tool_name, &tool_args);
    let access_allowed = crate::database::tool_calls::tool_access_allowed(db, tool_name, "user")
        .await
        .unwrap_or_else(|error| {
            eprintln!("[atlas] could not verify access to {tool_name}: {error}");
            false
        });
    if !access_allowed {
        let error = format!("Error: {tool_name} is disabled or not permitted by the tool registry.");
        let _ = record_tool_call(
            db,
            tool_name,
            &tool_args,
            &error,
            false,
            conversation_id,
            tool_name == "firewall_manager",
        )
        .await;
        send_correlated_tool_result(channel, &trace_id, &error);
        let message = format!("I could not complete that, sir: {error}");
        let _ = channel.send(message.clone());
        speak(voice, &message);
        return message;
    }

    let presented = match direct::execute(&call, db, conversation_id).await {
        Ok(output) => {
            let _ = record_tool_call(
                db,
                tool_name,
                &tool_args,
                &output,
                tool_result_succeeded(tool_name, &output),
                conversation_id,
                tool_name == "firewall_manager",
            )
            .await;
            send_correlated_tool_result(channel, &trace_id, &output);
            direct::present(&call, &output)
        }
        Err(e) => {
            let error = format!("Error: {e}");
            let _ = record_tool_call(
                db,
                tool_name,
                &tool_args,
                &error,
                false,
                conversation_id,
                tool_name == "firewall_manager",
            )
            .await;
            send_correlated_tool_result(channel, &trace_id, &error);
            let msg = format!("I could not complete that, sir: {e}");
            Presented {
                answer: msg.clone(),
                spoken: msg,
            }
        }
    };
    let _ = channel.send(presented.answer.clone());
    speak(voice, &presented.spoken);
    presented.answer
}

/// Retrieve the arguments for the exact tool invocation answered by Rig. Tool results may
/// arrive in a different order from tool-call announcements, so FIFO/name-only matching is unsafe.
fn take_tool_call_metadata(
    pending: &mut HashMap<String, (String, Value)>,
    call_id: &str,
    executed_tool_name: &str,
) -> (String, Value) {
    pending
        .remove(call_id)
        .unwrap_or_else(|| (executed_tool_name.to_string(), Value::Null))
}

/// Interpret common process exit markers in tool output. A command may return useful output
/// while exiting non-zero; preserve that distinction in the persistent audit trail.
fn tool_result_succeeded(tool_name: &str, result: &str) -> bool {
    let trimmed = result.trim_start();
    if trimmed.starts_with("Error:")
        || trimmed.starts_with("SECURITY BREACH BLOCKED:")
        || pipeline::is_offline_search_result(trimmed)
    {
        return false;
    }

    if matches!(tool_name, "execute_command" | "execute_python") {
        if let Some(code) = trimmed.lines().find_map(|line| {
            line.trim()
                .strip_prefix("Exit Code:")
                .and_then(|value| value.trim().parse::<i32>().ok())
        }) {
            return code == 0;
        }
    }
    true
}

/// Runs the SLM. `with_tools` selects the full agent (multi-turn, all tools) or a plain chat
/// completion. Everything is streamed live (text and tool markers), but only the model's own
/// text is returned for storage.
#[allow(clippy::too_many_arguments)]
async fn run_slm(
    ollama_client: &ollama::Client,
    model_id: &str,
    with_tools: bool,
    settings: &RuntimeSettings,
    capabilities: &ModelCapabilities,
    preamble: String,
    prompt: &String,
    turns: &[(Role, String)],
    db: &Surreal<Db>,
    conversation_id: &Option<String>,
    channel: &Channel<String>,
    voice: &mut Option<VoiceModule>,
) -> Result<String, String> {
    let agent = if with_tools {
        // Keep the Phase 2 multi-turn Rig agent and stream loop. The registry only narrows which
        // existing tools are offered for a prompt. Retrieval is bounded; if there are no stored
        // access restrictions, failures fall back to the Phase 2 tool list. Unknown/restricted
        // registry state fails closed rather than accidentally restoring disabled tools.
        let builder = ollama_client
            .agent(model_id)
            .default_max_turns(agent_max_turns(settings))
            .append_preamble(&preamble)
            .additional_params(slm_params(settings, capabilities));

        let remember = build_vector_store(db).ok().map(|vs| RememberTool {
            vector_store: vs,
            conversation_id: conversation_id.clone(),
        });
        // Reminder management is attached to the same Phase-2 Rig agent as an additional tool;
        // it is scoped to the active account and governed by the persistent registry. The
        // multi-turn stream loop, planner, routing, and provider orchestration are unchanged.
        let reminder = if let Some(user_id) = crate::database::tool_calls::current_user_id() {
            let allowed = tokio::time::timeout(
                std::time::Duration::from_secs(3),
                crate::database::tool_calls::tool_access_allowed(db, "manage_reminders", "user"),
            ).await.ok().and_then(|result| result.ok()).unwrap_or(false);
            if allowed {
                Some(ManageRemindersTool { db: db.clone(), user_id, vector_store: build_vector_store(db).ok() })
            } else { None }
        } else { None };
        // Unknown registry state is treated conservatively. The first catalogue read is inside
        // the timeout too, so a slow/unavailable database cannot hold the first model response.
        let mut has_registry_restrictions = true;
        let retrieval_result = match tokio::time::timeout(std::time::Duration::from_secs(4), async {
            let catalog = crate::database::tool_calls::load_tool_catalog(db).await?;
            has_registry_restrictions = catalog.iter().any(|record| {
                record.is_enabled == Some(false)
                    || record.allowed_user_types.as_ref().is_some_and(|roles| {
                        !roles.iter().any(|role| role == "*" || role == "user")
                    })
            });

            let mut toolset = ToolSet::default();
            toolset.add_retrieved_tool(ExecuteCommandTool);
            toolset.add_retrieved_tool(GetCommandHelpTool);
            toolset.add_retrieved_tool(ExecutePythonTool);
            toolset.add_retrieved_tool(document::CreateDocumentTool);
            toolset.add_retrieved_tool(WriteFileTool);
            toolset.add_retrieved_tool(ReadFileTool);
            toolset.add_retrieved_tool(ListDirTool);
            toolset.add_retrieved_tool(FindFilesTool);
            toolset.add_retrieved_tool(web::WebSearchTool);
            toolset.add_retrieved_tool(firewall::FirewallTool);

            let embedding_model = crate::database::document_memory::embedding_model()
                .map_err(|e| e.to_string())?;
            let schemas = toolset.schemas().map_err(|e| e.to_string())?;
            let mut missing_schemas: Vec<(ToolSchema, String)> = Vec::new();

            // Reuse persisted vectors only when both their text and dimensionality still match.
            // Stale or absent embeddings are rebuilt and written back to SurrealDB's tools table.
            for schema in &schemas {
                let embedding_text = schema.embedding_docs.join("\n");
                let tool_info = format!("Atlas tool: {}\n{}", schema.name, embedding_text);
                let cached = catalog.iter().find(|record| {
                    record.tool_info.lines().next()
                        .and_then(|line| line.strip_prefix("Atlas tool: ")) == Some(schema.name.as_str())
                });
                let allowed = cached
                    .map(|record| crate::database::tool_calls::tool_catalog_allows(record, "user"))
                    .unwrap_or(true);
                if !allowed {
                    continue;
                }
                let cache_matches = cached
                    .filter(|record| record.tool_info == tool_info)
                    .and_then(|record| record.embedding.as_ref())
                    .is_some_and(|vector| vector.len() == embedding_model.ndims());
                if !cache_matches {
                    missing_schemas.push((schema.clone(), tool_info));
                }
            }

            if !missing_schemas.is_empty() {
                let to_embed = missing_schemas
                    .iter()
                    .map(|(schema, _)| schema.clone())
                    .collect::<Vec<_>>();
                let generated = EmbeddingsBuilder::new(embedding_model.clone())
                    .documents(to_embed)
                    .map_err(|e| e.to_string())?
                    .build()
                    .await
                    .map_err(|e| e.to_string())?;
                for (schema, embeddings) in generated {
                    let Some(embedding) = embeddings.into_iter().next() else { continue; };
                    let tool_info = missing_schemas
                        .iter()
                        .find(|(missing, _)| missing.name == schema.name)
                        .map(|(_, info)| info.clone())
                        .unwrap_or_else(|| format!("Atlas tool: {}\n{}", schema.name, embedding.document));
                    crate::database::tool_calls::cache_tool_embedding(
                        db,
                        &schema.name,
                        &tool_info,
                        schema.name == "firewall_manager",
                        embedding.vec,
                    )
                    .await?;
                }
            }

            let refreshed_catalog = crate::database::tool_calls::load_tool_catalog(db).await?;
            let mut index_documents: Vec<(ToolSchema, Vec<Embedding>)> = Vec::new();
            let mut allowed_tool_count = 0usize;
            for schema in schemas {
                let Some(record) = refreshed_catalog.iter().find(|record| {
                    record.tool_info.lines().next()
                        .and_then(|line| line.strip_prefix("Atlas tool: ")) == Some(schema.name.as_str())
                }) else { continue; };
                if !crate::database::tool_calls::tool_catalog_allows(record, "user") {
                    continue;
                }
                allowed_tool_count += 1;
                let Some(vector) = record.embedding.as_ref() else { continue; };
                if vector.len() != embedding_model.ndims() { continue; }
                let embedding_text = schema.embedding_docs.join("\n");
                index_documents.push((schema, vec![Embedding {
                    document: embedding_text,
                    vec: vector.clone(),
                }]));
            }

            if allowed_tool_count == 0 {
                return Ok::<_, String>(None);
            }
            if index_documents.is_empty() {
                return Err("No valid cached embeddings are available for enabled tools".to_string());
            }
            let index = InMemoryVectorStore::from_documents_with_id_f(
                index_documents,
                |tool| tool.name.clone(),
            )
            .index(embedding_model);
            Ok::<_, String>(Some((index, toolset)))
        })
        .await {
            Ok(result) => result,
            Err(_) => Err("tool registry retrieval timed out after 4 seconds".to_string()),
        };

        match retrieval_result {
            Ok(Some((index, toolset))) => match (remember, reminder) {
                (Some(remember_tool), Some(reminder_tool)) => builder.retrieved_tools(5, index, toolset).tool(remember_tool).tool(reminder_tool).build(),
                (Some(remember_tool), None) => builder.retrieved_tools(5, index, toolset).tool(remember_tool).build(),
                (None, Some(reminder_tool)) => builder.retrieved_tools(5, index, toolset).tool(reminder_tool).build(),
                (None, None) => builder.retrieved_tools(5, index, toolset).build(),
            },
            Ok(None) => {
                // All tools are disabled for this role in the persistent registry.
                match (remember, reminder) {
                    (Some(remember_tool), Some(reminder_tool)) => builder.tool(remember_tool).tool(reminder_tool).build(),
                    (Some(remember_tool), None) => builder.tool(remember_tool).build(),
                    (None, Some(reminder_tool)) => builder.tool(reminder_tool).build(),
                    (None, None) => builder.build(),
                }
            }
            Err(error) => {
                eprintln!("[atlas] tool registry retrieval unavailable; degrading to a permission-safe tool set: {error}");
                if has_registry_restrictions {
                    // Do not re-expose tools that an administrator disabled if the retrieval
                    // index is unavailable. The chat still responds, but without registered tools.
                    match (remember, reminder) {
                        (Some(remember_tool), Some(reminder_tool)) => builder.tool(remember_tool).tool(reminder_tool).build(),
                        (Some(remember_tool), None) => builder.tool(remember_tool).build(),
                        (None, Some(reminder_tool)) => builder.tool(reminder_tool).build(),
                        (None, None) => builder.build(),
                    }
                } else {
                    let fallback = ollama_client
                        .agent(model_id)
                        .default_max_turns(agent_max_turns(settings))
                        .tool(ExecuteCommandTool)
                        .tool(GetCommandHelpTool)
                        .tool(ExecutePythonTool)
                        .tool(document::CreateDocumentTool)
                        .tool(WriteFileTool)
                        .tool(ReadFileTool)
                        .tool(ListDirTool)
                        .tool(FindFilesTool)
                        .tool(web::WebSearchTool)
                        .tool(firewall::FirewallTool)
                        .append_preamble(&preamble)
                        .additional_params(slm_params(settings, capabilities));
                    match (remember, reminder) {
                        (Some(remember_tool), Some(reminder_tool)) => fallback.tool(remember_tool).tool(reminder_tool).build(),
                        (Some(remember_tool), None) => fallback.tool(remember_tool).build(),
                        (None, Some(reminder_tool)) => fallback.tool(reminder_tool).build(),
                        (None, None) => fallback.build(),
                    }
                }
            }
        }
    } else {
        ollama_client
            .agent(model_id)
            .preamble(&preamble)
            .additional_params(slm_params(settings, capabilities))
            .build()
    };

    let rig_history = history::to_rig_messages(turns);
    let mut stream = agent.stream_chat(prompt, rig_history).await;
    let mut answer = String::new();
    let mut last_tool = String::new();
    let mut pending_tool_calls: HashMap<String, (String, Value)> = HashMap::new();

    loop {
        // Selecting cancellation against `next()` is important: checking a flag only after a
        // chunk arrives leaves Ollama generating indefinitely when the network stream stalls.
        // Breaking drops Rig's stream (and its reqwest response), closing the Ollama request.
        let next_chunk = tokio::select! {
            biased;
            _ = crate::providers::stop::cancelled() => break,
            item = stream.next() => item,
        };
        let Some(chunk) = next_chunk else { break; };
        match chunk {
            Ok(MultiTurnStreamItem::StreamAssistantItem(StreamedAssistantContent::Text(t))) => {
                answer.push_str(&t.text);
                if let Some(vm) = voice.as_mut() {
                    vm.push_text(&t.text);
                }
                let _ = channel.send(t.text);
            }
            Ok(MultiTurnStreamItem::StreamAssistantItem(StreamedAssistantContent::ToolCall {
                tool_call,
                ..
            })) => {
                last_tool = tool_call.function.name.clone();
                pending_tool_calls.insert(
                    tool_call.id.to_string(),
                    (tool_call.function.name.clone(), tool_call.function.arguments.clone()),
                );
                let _ = channel.send(format!(
                    "\n[TOOL_CALL]{}[/TOOL_CALL]\n",
                    json!({
                        "id": tool_call.id.to_string(),
                        "name": tool_call.function.name,
                        "args": tool_call.function.arguments
                    })
                ));
            }
            Ok(MultiTurnStreamItem::ToolExecutionCommitted { tool_call, .. }) => {
                let _ = channel.send(format!(
                    "\n[TOOL_EXECUTING]{}[/TOOL_EXECUTING]\n",
                    json!({ "id": tool_call.id.to_string(), "name": tool_call.function.name })
                ));
            }
            Ok(MultiTurnStreamItem::StreamUserItem(StreamedUserContent::ToolResult {
                tool_result,
                ..
            })) => {
                let result_text = tool_result
                    .content
                    .iter()
                    .map(|c| match c {
                        rig::message::ToolResultContent::Text(t) => t.text.clone(),
                        rig::message::ToolResultContent::Json { value } => value.to_string(),
                        _ => String::new(),
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                // Audit tool execution in the documented tool_calls entity. The detailed result
                // is persisted independently from chat history and clipped by the DB helper.
                let (tool_name, tool_args) = take_tool_call_metadata(
                    &mut pending_tool_calls,
                    tool_result.call.as_str(),
                    &tool_result.name,
                );
                let succeeded = tool_result_succeeded(&tool_name, &result_text);
                let _ = record_tool_call(
                    db,
                    &tool_name,
                    &tool_args,
                    &result_text,
                    succeeded,
                    conversation_id.as_deref(),
                    tool_name == "firewall_manager",
                )
                .await;
                if tool_name == "web_search" {
                    let query = tool_args.get("query").and_then(Value::as_str).unwrap_or("web search");
                    let summary = pipeline::parse_sources(&result_text)
                        .iter()
                        .map(|source| format!("{} ({})", source.title, source.url))
                        .collect::<Vec<_>>()
                        .join("\n");
                    let _ = record_research_query(
                        db, query, &summary, &result_text, conversation_id.as_deref()
                    ).await;
                }
                // Shown live only; tool results never enter `answer` or stored chat history.
                // Web pages are for the model, not the user: show titles and URLs only.
                if tool_name == "web_search" {
                    let display_result = if pipeline::is_offline_search_result(&result_text) {
                        "OFFLINE: no live web search was performed.".to_string()
                    } else {
                        pipeline::web_result_summary(&result_text)
                    };

                    send_correlated_tool_result(channel, tool_result.call.as_str(), &display_result);
                } else {
                    send_correlated_tool_result(channel, tool_result.call.as_str(), &result_text);
                }
            }
            Ok(_) => {}
            Err(e) => {
                let err_str = e.to_string();
                // Models that hit their output budget: keep the partial reply instead of erroring.
                if err_str.contains("finish_reason=Length")
                    || err_str.contains("ran out of output budget")
                {
                    let notice = "\n\n---\n⚠️ **Atlas Notice**: The model reached its output token limit before completing the response. The above output is partial. You may ask Atlas to continue from where it left off.\n";
                    let _ = channel.send(notice.to_string());
                    break;
                }
                // The agent used every allowed step without finishing. That is not a connection
                // problem, so do not blame a model swap: say what happened and keep the turn.
                if err_str.contains("MaxTurnsError") || err_str.contains("max turns") {
                    let last = if last_tool.is_empty() {
                        String::new()
                    } else {
                        format!(" The last tool I used was `{last_tool}`.")
                    };
                    let notice = format!(
                        "\n\n---\n⚠️ I used all of my working steps without finishing, sir — a step may have kept failing, or the task is too large to do in one go.{last} Try asking for one part at a time.\n"
                    );
                    let _ = channel.send(notice.clone());
                    if answer.trim().is_empty() {
                        answer =
                            format!("I could not finish that within my step limit, sir.{last}");
                    } else {
                        answer.push_str(&notice);
                    }
                    break;
                }
                // Any other stream failure (e.g. Ollama dropped the connection mid-turn because a
                // model swap ran it out of RAM): previously this returned Err straight out of
                // ollama_prompt_stream, so the caller never wrote anything to the DB. The chat's
                // activeChatId stayed a client-side "pending_" placeholder, so the user's very next
                // message ("go on") was sent as a brand-new conversation with no history at all —
                // which is what produced the generic "I am at your service, sir" reply. Falling
                // back to a spoken-plain error message here, instead of propagating Err, means the
                // turn (and whatever partial answer/tool output happened) still gets saved, so the
                // conversation keeps its context on the next message.
                let notice = format!(
                    "\n\n---\n⚠️ I ran into a problem partway through, sir: {err_str}\nIf a model was just switched, Ollama may still be swapping it in — please try again in a moment.\n"
                );
                let _ = channel.send(notice.clone());
                if answer.trim().is_empty() {
                    answer = format!("I could not complete that, sir: {err_str}");
                } else {
                    answer.push_str(&notice);
                }
                break;
            }
        }
    }

    if let Some(vm) = voice.as_mut() {
        vm.flush();
    }
    Ok(strip_think(&answer).trim().to_string())
}

/// `web_search` runs directly (the router chose it and the query comes from the user's own
/// words); the SLM then writes the answer from the results, with no tool loop.
/// Researched answer in chat: the SLM writes the query, `web_search` runs (the page text is for the
/// SLM; the user only sees titles and URLs), then the SLM answers from the results.
#[allow(clippy::too_many_arguments)]
async fn run_search_then_answer(
    ollama_client: &ollama::Client,
    model_id: &str,
    think: bool,
    settings: &RuntimeSettings,
    capabilities: &ModelCapabilities,
    fallback_query: String,
    message: &String,
    turns: &[(Role, String)],
    db: &Surreal<Db>,
    conversation_id: &Option<String>,
    channel: &Channel<String>,
    voice: &mut Option<VoiceModule>,
) -> Result<String, String> {
    // "is Pedigree good for Rex" needs the remembered breed both to search well and to answer.
    let mut memories = recall(db, message, conversation_id.as_deref()).await;
    if let Some(chat_id) = conversation_id.as_deref() {
        if let Ok(context) = crate::database::tool_calls::load_chat_research_context(db, chat_id, 8000).await {
            if !context.is_empty() { memories.push(context); }
        }
    }
    pipeline::stage(channel, "Searching", "writing the search query");
    let query = rewrite_query(
        ollama_client,
        model_id,
        message,
        turns,
        &memories,
        &fallback_query,
        settings,
        capabilities,
    )
    .await;

    let mut candidates = vec![query.clone()];
    if !fallback_query.is_empty() && fallback_query != query {
        candidates.push(fallback_query.clone());
    }
    let search = pipeline::search_sources(
        channel,
        "Searching",
        &candidates,
        3,
        4,
        db,
        conversation_id.as_deref(),
    )
    .await;
    let (prompt, preamble) = if !search.sources.is_empty() {
        let context = pipeline::format_sources(&search.sources, SEARCH_CONTEXT_CHARS);
        (
            format!("Web search results for \"{query}\":\n\n{context}\n\n---\nUser question: {message}\n\nAnswer exactly what was asked, using the results above."),
            with_memories(format!("{PERSONA}\n\n{SEARCH_RULES}"), &memories),
        )
    } else if search.offline {
        let offline_prompt = format!(
            "The web scraper explicitly reported that the computer is OFFLINE. No live web search was performed and there are no current sources.\n\nUser question: {message}\n\nAnswer from general model knowledge only if you can. Clearly state that you are offline and that time-sensitive/current facts could not be verified. Do not cite imaginary sources or imply that you searched. If the question depends on current facts that you cannot know, say so."
        );
        (offline_prompt, with_memories(format!("{PERSONA}\n\nYou are answering offline. Be transparent about the lack of live verification."), &memories))
    } else {
        let msg = format!(
            "I tried searching for \"{query}\", sir, but no readable pages came back. I cannot verify the current answer from web sources. You can rephrase the query, or ask me to answer from what I already know."
        );
        pipeline::stage(channel, "Stopped", "");
        let _ = channel.send(msg.clone());
        speak(voice, "I found no readable sources, sir.");
        return Ok(msg);
    };
    let answer = run_slm(
        ollama_client,
        model_id,
        false,
        settings,
        capabilities,
        preamble,
        &prompt,
        turns,
        db,
        conversation_id,
        channel,
        voice,
    )
    .await;
    pipeline::stage(channel, "Done", "");
    answer
}

/// Local-first pipeline: deterministic routing handles explicit intents; the selected SLM
/// handles conversation and complex planning without a second resident routing model.
pub async fn ollama_prompt_stream(
    model_id: String,
    history_msgs: &[ChatMessage],
    message: &String,
    think: bool,
    settings: RuntimeSettings,
    db: Surreal<Db>,
    channel: Channel<String>,
    conversation_id: Option<String>,
) -> Result<String, String> {
    let turn_lock = SLM_TURN_LOCK.get_or_init(|| tokio::sync::Mutex::new(()));
    let _turn_guard = turn_lock.lock().await;
    // Clear only after acquiring the serialized Ollama turn lock. A new turn must not erase
    // a Stop request while the previous HTTP stream is still unwinding.
    crate::providers::stop::clear();
    prepare_slm_model(&model_id).await;
    let ollama_client = build_ollama_client()?;
    let capabilities = discover_model_capabilities(&model_id).await;
    let mut voice_module = VoiceModule::new().ok();

    // 1. Deterministic front door: explicit document/remember/research intent is routed in code.
    // Ambiguous and multi-step requests are delegated to the selected Qwen model.
    let (plan, route) = router::plan_request(history_msgs, message);
    let _ = channel.send(route.marker());

    // 2. Previous turns (user input + model output only) for whichever SLM path runs.
    let turns = history::recent_turns(
        history_msgs,
        slm_history_tokens(settings.num_ctx),
        SLM_HISTORY_MESSAGE_CHARS,
    );

    let answer = match plan {
        Plan::Direct(call) => {
            run_direct(
                call,
                &db,
                conversation_id.as_deref(),
                &channel,
                &mut voice_module,
            )
            .await
        }
        Plan::SearchThenAnswer { query } => run_search_then_answer(
            &ollama_client,
            &model_id,
            think,
            &settings,
            &capabilities,
            query,
            message,
            &turns,
            &db,
            &conversation_id,
            &channel,
            &mut voice_module,
        )
        .await
        .unwrap_or_else(|e| format!("I could not complete that search, sir: {e}")),
        Plan::Chat => {
            let mut preamble = with_recall(
                format!("{PERSONA}\n\n{CHAT_RULES}"),
                &db,
                message,
                conversation_id.as_deref(),
            )
            .await;
            if let Some(chat_id) = conversation_id.as_deref() {
                if let Ok(context) = crate::database::tool_calls::load_chat_research_context(&db, chat_id, 8000).await {
                    if !context.is_empty() { preamble.push_str("\n\n"); preamble.push_str(&context); }
                }
            }
            run_slm(
                &ollama_client,
                &model_id,
                false,
                &settings,
                &capabilities,
                preamble,
                message,
                &turns,
                &db,
                &conversation_id,
                &channel,
                &mut voice_module,
            )
            .await
            .unwrap_or_else(|e| format!("I could not complete that, sir: {e}"))
        }
        Plan::Pipeline { deliverable, basis } => {
            let mut memories = recall(&db, message, conversation_id.as_deref()).await;
            if let Some(chat_id) = conversation_id.as_deref() {
                if let Ok(context) = crate::database::tool_calls::load_chat_research_context(&db, chat_id, 8000).await {
                    if !context.is_empty() { memories.push(context); }
                }
            }
            // A worker-stage failure (planning, reading, writing) still ends the turn with a
            // spoken message rather than propagating Err: an Err here previously meant nothing
            // was persisted to the DB at all, and the next message would look like a brand-new,
            // context-free conversation (see the note in run_slm's stream-error handling above).
            let pipeline_turns = if basis == pipeline::Basis::Conversation {
                // The normal SLM history is aggressively clipped for context/RAM control. A
                // document conversion needs the actual previous answer, though; otherwise a
                // long answer can disappear from the window and Atlas silently switches to Web.
                let mut compact = turns.clone();
                if let Some(prior) = pipeline::last_substantive_answer(history_msgs) {
                    if !compact.iter().any(|(role, text)| {
                        matches!(role, Role::Assistant) && text.trim() == prior.trim()
                    }) {
                        compact.push((Role::Assistant, prior));
                    }
                }
                compact
            } else {
                turns.clone()
            };
            pipeline::run_pipeline(
                &ollama_client,
                &model_id,
                deliverable,
                basis,
                message,
                &pipeline_turns,
                &memories,
                &settings,
                &capabilities,
                &db,
                conversation_id.as_deref(),
                &channel,
                &mut voice_module,
            )
            .await
            .unwrap_or_else(|e| {
                let msg = format!("I could not finish building that, sir: {e}");
                let _ = channel.send(msg.clone());
                msg
            })
        }
        Plan::Agent => {
            let mut preamble = with_recall(
                load_system_prompt(think),
                &db,
                message,
                conversation_id.as_deref(),
            )
            .await;
            if let Some(chat_id) = conversation_id.as_deref() {
                if let Ok(context) = crate::database::tool_calls::load_chat_research_context(&db, chat_id, 8000).await {
                    if !context.is_empty() { preamble.push_str("\n\n"); preamble.push_str(&context); }
                }
            }
            if is_compound_request(message) {
                pipeline::stage(&channel, "Planning", "preparing an ordered execution plan");
                if let Some(plan_text) = plan_agent_task(
                    &ollama_client,
                    &model_id,
                    message,
                    &turns,
                    &settings,
                    &capabilities,
                )
                .await
                {
                    preamble.push_str(&plan_text);
                    pipeline::stage(&channel, "Planned", "ordered steps ready for execution");
                } else {
                    pipeline::stage(
                        &channel,
                        "Planning",
                        "using the normal tool loop; structured plan was unavailable",
                    );
                }
            }
            let agent_turns = history::recent_turns(
                history_msgs,
                (slm_history_tokens(settings.num_ctx) / 2).max(900),
                SLM_HISTORY_MESSAGE_CHARS,
            );
            run_slm(
                &ollama_client,
                &model_id,
                true,
                &settings,
                &capabilities,
                preamble,
                message,
                &agent_turns,
                &db,
                &conversation_id,
                &channel,
                &mut voice_module,
            )
            .await
            .unwrap_or_else(|e| format!("I could not complete that, sir: {e}"))
        }
    };

    if let Some(conv_id) = conversation_id {
        let client_clone = ollama_client.clone();
        let model_clone = model_id.clone();
        let prompt_clone = message.clone();
        let resp_clone = answer.clone();
        let db_clone = db.clone();
        tokio::spawn(async move {
            evaluate_and_persist_insights(
                &client_clone,
                &model_clone,
                &prompt_clone,
                &resp_clone,
                db_clone,
                &conv_id,
            )
            .await;
        });
    }

    Ok(answer)
}

/// `ollama list` columns: NAME ID SIZE UNIT MODIFIED... (e.g. `qwen3:4b  ab12  2.5 GB  3 weeks ago`).
pub async fn list_ollama_models() -> Vec<String> {
    let output = tokio::process::Command::new("ollama")
        .arg("list")
        .output()
        .await;

    if let Ok(out) = output {
        if out.status.success() {
            let output_str = String::from_utf8_lossy(&out.stdout);
            return output_str
                .lines()
                .skip(1)
                .filter_map(|line| line.split_whitespace().next().map(str::to_string))
                .collect();
        }
    }
    Vec::new()
}

pub async fn set_chat_name(conversation: String) -> Result<String> {
    // Chat titles are UI metadata, not a reasoning task. Avoid loading another Ollama model just
    // to name a chat; this also removes a source of RAM contention with the user's selected SLM.
    let first_user = conversation
        .lines()
        .find_map(|line| {
            line.strip_prefix("User : ")
                .or_else(|| line.strip_prefix("User: "))
        })
        .unwrap_or_else(|| conversation.trim());
    let words: Vec<String> = first_user
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '_'))
        .filter(|w| !w.is_empty())
        .take(6)
        .map(|w| w.to_string())
        .collect();
    if words.is_empty() {
        Ok("New Chat".to_string())
    } else {
        Ok(words.join(" "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_result_metadata_is_matched_by_call_id_not_completion_order() {
        let mut pending = HashMap::new();
        pending.insert(
            "call-search".to_string(),
            ("web_search".to_string(), json!({"query": "G20"})),
        );
        pending.insert(
            "call-document".to_string(),
            ("create_document".to_string(), json!({"format": "docx"})),
        );

        // Simulate the document result arriving before the search result.
        let (name, args) = take_tool_call_metadata(&mut pending, "call-document", "create_document");
        assert_eq!(name, "create_document");
        assert_eq!(args["format"], "docx");

        let (name, args) = take_tool_call_metadata(&mut pending, "call-search", "web_search");
        assert_eq!(name, "web_search");
        assert_eq!(args["query"], "G20");
        assert!(pending.is_empty());
    }

    #[test]
    fn cleans_rewriter_output() {
        assert_eq!(
            clean_query("Fedora 43 release features").as_deref(),
            Some("Fedora 43 release features")
        );
        assert_eq!(
            clean_query("\n  Query: \"Fedora 43 new features\"  \nextra line").as_deref(),
            Some("Fedora 43 new features")
        );
        assert_eq!(
            clean_query("- **best dog food for German Shepherd**").as_deref(),
            Some("best dog food for German Shepherd")
        );
        assert_eq!(clean_query("   \n  "), None);
        assert_eq!(clean_query(&"word ".repeat(60)), None);
    }

    #[test]
    fn validates_ephemeral_agent_plan_schema_and_step_allowlist() {
        let valid = r#"{"goal":"Research a topic and save it","steps":[{"objective":"Find sources","capability":"RESEARCH","success_check":"At least two source records"}]}"#;
        let plan = validate_agent_task_plan(valid).unwrap();
        assert_eq!(plan.steps[0].capability, "research");
        assert!(validate_agent_task_plan(r#"{"goal":"x","steps":[{"objective":"run","capability":"shell","success_check":"done"}]}"#).is_none());
        assert!(validate_agent_task_plan(r#"{"goal":"x","steps":[],"extra":true}"#).is_none());
    }

    #[test]
    fn memories_are_prepended_only_when_present() {
        assert_eq!(with_memories("PREAMBLE".to_string(), &[]), "PREAMBLE");
        let out = with_memories(
            "PREAMBLE".to_string(),
            &["Rex is a German Shepherd".to_string()],
        );
        assert!(out.contains("- Rex is a German Shepherd"));
        assert!(out.ends_with("PREAMBLE"));
    }

    #[test]
    fn irrelevant_memory_is_filtered_before_prompt_injection() {
        let memories = vec![
            "Rex is a German Shepherd".to_string(),
            "User prefers dark mode".to_string(),
        ];
        let kept = filter_memory_recall("What breed is rex?", memories.clone());
        assert_eq!(kept, vec!["Rex is a German Shepherd"]);
        assert!(filter_memory_recall("what time is it", memories).is_empty());
    }

    #[test]
    fn the_agent_prompt_is_compiled_in_and_short() {
        assert!(EMBEDDED_AGENT_PROMPT.contains("create_document"));
        // The SLM context is 8k tokens shared with history and tool output: keep the prompt lean.
        assert!(
            EMBEDDED_AGENT_PROMPT.chars().count() < 3200,
            "{} chars",
            EMBEDDED_AGENT_PROMPT.chars().count()
        );
    }
}
