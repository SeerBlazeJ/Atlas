//! Multi-agent pipeline for "make me a document" requests.
//!
//! A small model asked to do the whole job in one agent loop has to decide to call tools, do the
//! research, and write correct Python; it usually skips research and invents the file. Here the
//! *master* is plain Rust: it fixes the stages and their order, and each *worker* is the same
//! SLM (RAM is the limit) given one narrow text job with no tool-calling at all:
//!
//! ```text
//!   Planner ─→ Source of facts ──────────────────────→ Section writers ─→ Builder
//!   SLM        Web:          web_search + Extractors     SLM, one call     fixed script
//!   title,                   (per source, tagged [S1])   per section       (docx/pdf/pptx)
//!   queries,   Conversation: the assistant's earlier answer
//!   sections   Knowledge:    the model's own knowledge, clearly marked
//! ```
//!
//! Workers run one after another: Ollama serves a single loaded model, so parallel calls would
//! only queue while growing the KV cache. Raw web pages never reach the chat UI; only compact
//! stage chips and a source list do.

use crate::database::tool_calls::{record_research_query, record_tool_call};
use crate::providers::ollama::{send_correlated_tool_result, send_tool_start, speak};
use crate::providers::settings::{ModelCapabilities, RuntimeSettings};
use crate::providers::structures::{
    clean_assistant_history, sanitize_marker_text, strip_think, ChatMessage, Role,
};
use crate::tools::document::{self, DocumentBlock, DocumentSection, DocumentSource, DocumentSpec};
use crate::tools::web::{WebSearchArgs, WebSearchTool};
use crate::voice::tts::VoiceModule;
use rig::client::AgentClientExt;
use rig::completion::Prompt;
use rig::providers::ollama;
use serde::Deserialize;
use serde_json::{json, Value};
use surrealdb::{engine::local::Db, Surreal};
use tauri::ipc::Channel;

const MAX_QUERIES: usize = 3;
const RESULTS_PER_QUERY: u8 = 3;
const MAX_SOURCES: usize = 6;
const MAX_SECTIONS: usize = 7;
/// Page text handed to one extractor call (~2k tokens; the SLM context is configurable).
const SOURCE_CLIP_CHARS: usize = 6000;
const NOTES_PER_SOURCE_CHARS: usize = 1500;
/// All notes handed to one section writer (~2.7k tokens, leaving room for the answer).
const NOTES_CONTEXT_CHARS: usize = 8000;

const DEFAULT_SECTIONS: [&str; 6] = [
    "Executive Summary",
    "Background",
    "What Happened",
    "Key Decisions",
    "Impact and Implications",
    "Outlook",
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Deliverable {
    Docx,
    Pdf,
    Pptx,
    /// No file: the researched answer is written into the chat.
    Chat,
}

impl Deliverable {
    pub fn ext(&self) -> &'static str {
        match self {
            Deliverable::Docx => "docx",
            Deliverable::Pdf => "pdf",
            Deliverable::Pptx => "pptx",
            Deliverable::Chat => "",
        }
    }

    pub fn from_label(label: &str) -> Option<Deliverable> {
        match label {
            "docx" => Some(Deliverable::Docx),
            "pdf" => Some(Deliverable::Pdf),
            "pptx" => Some(Deliverable::Pptx),
            "none" => Some(Deliverable::Chat),
            _ => None,
        }
    }

    fn noun(&self) -> &'static str {
        match self {
            Deliverable::Pptx => "presentation",
            _ => "report",
        }
    }
}

/// A file type the user named outright beats any classifier.
pub fn deliverable_from_text(message: &str) -> Option<Deliverable> {
    let m = message.to_lowercase();
    if m.contains("docx")
        || m.contains("word doc")
        || m.contains("word document")
        || m.contains("word file")
        || m.contains("word report")
        || m.contains("microsoft word")
        || m.contains(" in word")
    {
        Some(Deliverable::Docx)
    } else if m.contains("pptx")
        || m.contains("powerpoint")
        || m.contains("slide")
        || m.contains("presentation")
        || m.contains(" deck")
        || m.split_whitespace()
            .any(|w| w.trim_matches(|c: char| !c.is_alphanumeric()) == "ppt")
    {
        Some(Deliverable::Pptx)
    } else if m.contains("pdf") {
        Some(Deliverable::Pdf)
    } else {
        None
    }
}

/// Keyword backstop used when the routing model is unavailable or unsure: a named document
/// format plus a writing/research verb is unmistakably a document project.
pub fn looks_like_document_project(message: &str) -> Option<Deliverable> {
    let deliverable = deliverable_from_text(message)?;
    let m = message.to_lowercase();
    let verbs = [
        "report",
        "research",
        "summary",
        "brief",
        "analysis",
        "overview",
        "draft",
        "write",
        "prepare",
        "generate",
        "create",
        "make",
        "build",
        "put together",
        "give me a",
        "give me the",
    ];
    if verbs.iter().any(|v| m.contains(v)) {
        Some(deliverable)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------------------------
// Where the document's facts come from
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Basis {
    /// Fresh web research: search, read the sources, write from the notes.
    Web,
    /// The assistant's previous answer ("turn that into a pptx"): no new research.
    Conversation,
    /// The model's own knowledge plus what the user said (letters, plans...). Marked unsourced.
    Knowledge,
}

impl Basis {
    pub fn describe(&self) -> &'static str {
        match self {
            Basis::Web => "research, notes, sections",
            Basis::Conversation => "earlier answer, sections",
            Basis::Knowledge => "sections from general knowledge",
        }
    }
}

fn has_any(text: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| text.contains(n))
}

pub fn wants_web(message: &str) -> bool {
    has_any(
        &message.to_lowercase(),
        &[
            "research",
            "search",
            "look up",
            "look into",
            "internet",
            "online",
            "on the web",
            "latest",
            "current",
            "news",
            "recent",
        ],
    )
}

pub fn wants_no_research(message: &str) -> bool {
    has_any(
        &message.to_lowercase(),
        &[
            "from what you know",
            "without research",
            "no research",
            "without searching",
            "from your knowledge",
            "from memory",
            "don't search",
            "do not search",
            "no web",
        ],
    )
}

pub fn refers_to_conversation(message: &str) -> bool {
    has_any(
        &message.to_lowercase(),
        &[
            "our conversation",
            "this conversation",
            "our chat",
            "this chat",
            "the above",
            "we discussed",
            "you just",
            "previous answer",
            "your last answer",
            "your answer",
            "that answer",
            "those details",
            "the details",
            "from above",
            "so far",
            "make that",
            "turn that",
            "convert that",
            "use that",
            "put that",
            "do that",
        ],
    )
}

/// "... on the Linux kernel", "... about RISC-V": the message carries its own topic.
pub fn has_topic_marker(message: &str) -> bool {
    has_any(
        &format!(" {} ", message.to_lowercase()),
        &[" on ", " about ", " regarding ", " covering "],
    )
}

/// "make it more elaborate", "too shallow": a request to redo the previous document.
pub fn is_revision_request(message: &str) -> bool {
    let lower = message.to_lowercase();
    let words: std::collections::HashSet<&str> = lower
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
        .collect();
    [
        "elaborate",
        "shallow",
        "expand",
        "longer",
        "redo",
        "revise",
        "improve",
        "rewrite",
        "detailed",
        "fix",
        "proper",
        "correct",
        "repair",
    ]
    .iter()
    .any(|w| words.contains(w))
        || has_any(
            &lower,
            &["more detail", "too short", "add more", "more depth"],
        )
        || words.contains("again")
}

/// A chat answer (no file) is only worth the multi-stage pipeline when a structured report or
/// brief was asked for; a plain question that needs research is answered by one search instead.
pub fn wants_structured_report(message: &str) -> bool {
    has_any(
        &message.to_lowercase(),
        &[
            "report",
            "briefing",
            "executive summary",
            "white paper",
            "whitepaper",
            "in-depth",
            "in depth",
            "comprehensive",
            "detailed analysis",
        ],
    )
}

/// Decide what the document is built from. Explicit words beat the classifier; the classifier's
/// "needs research" probability only decides the cases the words leave open.
pub fn choose_basis(
    message: &str,
    router_research: f64,
    has_prior_answer: bool,
    is_revision: bool,
) -> Basis {
    if wants_no_research(message) {
        return Basis::Knowledge;
    }
    if !wants_web(message) && ((has_prior_answer && refers_to_conversation(message)) || is_revision)
    {
        return Basis::Conversation;
    }
    if wants_web(message) {
        return Basis::Web;
    }
    let topic = has_topic_marker(message);
    if has_prior_answer && message.split_whitespace().count() <= 8 && !topic {
        return Basis::Conversation;
    }
    if topic || router_research >= 0.5 {
        Basis::Web
    } else {
        Basis::Knowledge
    }
}

const FORMAT_WORDS: &[&str] = &[
    "presentation",
    "presentations",
    "powerpoint",
    "pptx",
    "ppt",
    "slides",
    "slide",
    "slideshow",
    "deck",
    "pdf",
    "docx",
];

const QUERY_FILLER_WORDS: &[&str] = &[
    "make", "create", "generate", "prepare", "build", "write", "give", "me", "the", "a", "an",
    "please", "tell", "show", "research", "search", "internet", "online", "web",
];

/// Search queries must describe the subject, not the requested artifact or the user's command.
/// This deterministic cleanup is deliberately conservative: it removes common request/output
/// boilerplate but keeps names, versions, dates and technical terms intact.
pub fn sanitize_query(query: &str) -> String {
    let mut text = query
        .trim()
        .trim_matches(|c: char| matches!(c, '"' | '\'' | '`'))
        .to_string();
    let lower = text.to_lowercase();
    for marker in [" on ", " about ", " regarding ", " covering "] {
        if let Some(pos) = lower.find(marker) {
            let prefix = &lower[..pos];
            if prefix.contains("presentation")
                || prefix.contains("powerpoint")
                || prefix.contains("slides")
                || prefix.contains("ppt")
                || prefix.contains("report")
                || prefix.contains("document")
            {
                text = text[pos + marker.len()..].trim().to_string();
                break;
            }
        }
    }
    let mut kept = Vec::new();
    for raw in text.split_whitespace() {
        let bare = raw
            .trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '_')
            .to_lowercase();
        if bare.is_empty() || FORMAT_WORDS.contains(&bare.as_str()) {
            continue;
        }
        if QUERY_FILLER_WORDS.contains(&bare.as_str()) {
            continue;
        }
        kept.push(raw.trim_matches(|c: char| c == ',' || c == ';' || c == ':'));
    }
    let cleaned = kept
        .into_iter()
        .filter(|x| !x.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if cleaned.trim().is_empty() {
        query.trim().to_string()
    } else {
        cleaned.chars().take(180).collect()
    }
}

/// For relative-recency requests, do not rely solely on the SLM planner to guess an event year.
/// Replace its possibly stale year-specific searches with three date-scoped queries. This is
/// particularly important for recurring events such as the G20 Leaders' Summit.
fn latest_request_queries(message: &str, today: &str) -> Option<Vec<String>> {
    let lower = message.to_lowercase();
    let words: std::collections::HashSet<&str> = lower
        .split_whitespace()
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()))
        .collect();
    let asks_latest = words.contains("last")
        || words.contains("latest")
        || (words.contains("most") && words.contains("recent"));
    if !asks_latest {
        return None;
    }

    let topic = sanitize_query(message)
        .split_whitespace()
        .filter(|word| {
            !matches!(
                word.trim_matches(|c: char| !c.is_alphanumeric())
                    .to_lowercase()
                    .as_str(),
                "last" | "latest" | "most" | "recent"
            )
        })
        .collect::<Vec<_>>()
        .join(" ");
    if topic.trim().is_empty() {
        return None;
    }

    Some(vec![
        format!(
            "{topic} latest completed event official announcement or declaration as of {today}"
        ),
        format!(
            "{topic} most recent completed event outcomes decisions and commitments as of {today}"
        ),
        format!("{topic} latest completed event impact and analysis as of {today}"),
    ])
}

/// Replies that are not usable source material for a follow-up ("make that a docx").
const NON_SOURCE_LEADS: &[&str] = &[
    "I could not",
    "The sources I retrieved",
    "I ran into a problem",
    "The draft was written",
    "I searched for",
    "The report is ready",
    "The presentation is ready",
    "The web search failed",
];
const MIN_SUBSTANTIVE_CHARS: usize = 400;

fn is_substantive(text: &str) -> bool {
    text.chars().count() >= MIN_SUBSTANTIVE_CHARS
        && !NON_SOURCE_LEADS.iter().any(|lead| text.starts_with(lead))
}

/// The assistant's most recent answer that is long enough to build a document from.
pub fn last_substantive_answer(history: &[ChatMessage]) -> Option<String> {
    history
        .iter()
        .rev()
        .filter(|m| matches!(m.role, Role::Assistant))
        .map(|m| clean_assistant_history(&m.content))
        .find(|t| is_substantive(t))
}

fn last_substantive_turn(turns: &[(Role, String)]) -> Option<&str> {
    turns
        .iter()
        .rev()
        .filter(|(role, _)| matches!(role, Role::Assistant))
        .map(|(_, text)| text.as_str())
        .find(|t| is_substantive(t))
}

/// File type of the last document this pipeline saved ("Saved to `/path/x.docx`").
pub fn last_file_type(history: &[ChatMessage]) -> Option<Deliverable> {
    for m in history
        .iter()
        .rev()
        .filter(|m| matches!(m.role, Role::Assistant))
    {
        if let Some(i) = m.content.find("Saved to `") {
            let rest = &m.content[i + "Saved to `".len()..];
            if let Some(j) = rest.find('`') {
                let path = rest[..j].to_lowercase();
                return if path.ends_with(".docx") {
                    Some(Deliverable::Docx)
                } else if path.ends_with(".pdf") {
                    Some(Deliverable::Pdf)
                } else if path.ends_with(".pptx") {
                    Some(Deliverable::Pptx)
                } else {
                    None
                };
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------------------------
// Parsing helpers (pure)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Default, PartialEq)]
pub struct WorkPlan {
    pub title: Option<String>,
    pub queries: Vec<String>,
    pub sections: Vec<String>,
}

/// Parse the planner's `TITLE:` / `QUERY:` / `SECTION:` lines, tolerating bullets, numbering and
/// markdown emphasis around them.
pub fn parse_plan(text: &str) -> WorkPlan {
    let mut plan = WorkPlan::default();
    for line in text.lines() {
        let line = line.trim().trim_start_matches(|c: char| {
            matches!(c, '-' | '*' | '#' | '•' | '.' | ')')
                || c.is_ascii_digit()
                || c.is_whitespace()
        });
        let (key, value) = match line.split_once(':') {
            Some(kv) => kv,
            None => continue,
        };
        let key = key.trim().trim_matches('*').to_uppercase();
        let value = value
            .trim_matches(|c: char| c == '*' || c == '"' || c.is_whitespace())
            .to_string();
        if value.is_empty() {
            continue;
        }
        match key.as_str() {
            "TITLE" if plan.title.is_none() => plan.title = Some(value.chars().take(100).collect()),
            "QUERY" => {
                let q: String = value.chars().take(120).collect();
                if !plan.queries.contains(&q) && plan.queries.len() < MAX_QUERIES {
                    plan.queries.push(q);
                }
            }
            "SECTION" => {
                let s: String = value.chars().take(80).collect();
                if !plan.sections.contains(&s) && plan.sections.len() < MAX_SECTIONS {
                    plan.sections.push(s);
                }
            }
            _ => {}
        }
    }
    plan
}

#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub title: String,
    pub url: String,
    pub content: String,
}

/// Split the `web_search` tool's Markdown (`### Source N: title` / `**URL:**` / `**Content:**`)
/// back into sources. Error entries and empty pages are dropped.
pub fn parse_sources(results: &str) -> Vec<Source> {
    let mut out = Vec::new();
    for chunk in results.split("### Source ").skip(1) {
        let (head, rest) = chunk.split_once('\n').unwrap_or((chunk, ""));
        let title = head.splitn(2, ": ").nth(1).unwrap_or("").trim().to_string();
        if title.is_empty() || title == "Error" {
            continue;
        }
        let url = rest
            .lines()
            .find_map(|l| l.trim().strip_prefix("**URL:**"))
            .map(|u| u.trim().to_string())
            .unwrap_or_default();
        let content = match rest.split_once("**Content:**") {
            Some((_, c)) => c.trim().trim_end_matches("---").trim().to_string(),
            None => String::new(),
        };
        if content.is_empty() {
            continue;
        }
        out.push(Source {
            title,
            url,
            content,
        });
    }
    out
}

/// What the UI shows for a `web_search` result instead of the page text: titles and URLs only.
/// The full text goes to the model, not the user.
pub fn web_result_summary(results: &str) -> String {
    let sources = parse_sources(results);
    if sources.is_empty() {
        return "No readable sources were returned.".to_string();
    }
    let list: Vec<String> = sources
        .iter()
        .enumerate()
        .map(|(i, s)| format!("{}. {} ({})", i + 1, s.title, s.url))
        .collect();
    format!(
        "{} source(s) read. Page content is passed to the model, not shown here.\n{}",
        sources.len(),
        list.join("\n")
    )
}

/// Execute the existing Java-backed scraper for a bounded set of queries, normalize and deduplicate
/// returned sources, and persist both the tool-call audit record and the documented research row.
/// Network/search failures are recorded and treated as missing evidence rather than panics.
#[derive(Debug, Default)]
pub struct SearchOutcome {
    pub sources: Vec<Source>,
    pub offline: bool,
    pub denied: Option<String>,
}

pub fn is_offline_search_result(raw: &str) -> bool {
    raw.to_ascii_lowercase().contains("offline:")
}

pub async fn search_sources(
    channel: &Channel<String>,
    stage_name: &str,
    queries: &[String],
    results_per_query: u8,
    max_sources: usize,
    db: &Surreal<Db>,
    conversation_id: Option<&str>,
) -> SearchOutcome {
    let user_id = crate::database::tool_calls::current_user_id();
    let role = crate::database::tool_calls::current_user_role();
    let allowed = crate::database::tool_calls::tool_access_allowed(
        db, "web_search", user_id.as_ref(), &role,
    ).await.unwrap_or(false);
    if !allowed {
        return SearchOutcome {
            denied: Some("web_search is disabled or not permitted by administrator policy.".into()),
            ..SearchOutcome::default()
        };
    }

    let mut collected: Vec<Source> = Vec::new();
    let mut offline = false;
    let mut seen_urls = std::collections::HashSet::new();
    let total_queries = queries.len().min(MAX_QUERIES);

    for (index, query) in queries.iter().take(MAX_QUERIES).enumerate() {
        if collected.len() >= max_sources {
            break;
        }
        let clean = sanitize_query(query);
        if clean.trim().is_empty() {
            continue;
        }
        stage(
            channel,
            stage_name,
            &format!(
                "query {}/{}: {}",
                index + 1,
                total_queries,
                clip(&clean, 100)
            ),
        );
        let args = WebSearchArgs {
            query: clean.clone(),
            max_results: results_per_query.max(1),
        };
        let trace_id = send_tool_start(
            channel,
            "web_search",
            &json!({"query": clean, "max_results": args.max_results}),
        );

        match WebSearchTool.run(args).await {
            Ok(raw) => {
                // The Java scraper returns a structured OFFLINE marker rather than a generic
                // parse failure. Keep that distinction so the caller can answer from local
                // knowledge while explicitly disclosing that live sources were unavailable.
                let query_offline = is_offline_search_result(&raw);
                offline |= query_offline;
                let parsed = parse_sources(&raw);
                let summary = parsed
                    .iter()
                    .map(|s| format!("{} ({})", s.title, s.url))
                    .collect::<Vec<_>>()
                    .join("\n");
                let succeeded = !parsed.is_empty();
                let tool_result = if succeeded {
                    raw.clone()
                } else {
                    format!(
                        "{}No readable sources returned. {raw}",
                        if query_offline { "OFFLINE: " } else { "" }
                    )
                };
                let _ = record_tool_call(
                    db,
                    "web_search",
                    &json!({"query": clean, "max_results": results_per_query}),
                    &tool_result,
                    succeeded,
                    conversation_id,
                    false,
                )
                .await;
                let _ = record_research_query(db, &clean, &summary, &raw, conversation_id).await;
                let visible_result = if query_offline {
                    "OFFLINE: no live web search was performed. Atlas will continue only from local knowledge and label the answer as unverified.".to_string()
                } else {
                    web_result_summary(&raw)
                };
                send_correlated_tool_result(channel, &trace_id, &visible_result);
                for source in parsed {
                    let key = source.url.trim().trim_end_matches('/').to_ascii_lowercase();
                    let unique = if key.is_empty() {
                        format!(
                            "{}:{}",
                            source.title,
                            source.content.chars().take(80).collect::<String>()
                        )
                    } else {
                        key
                    };
                    if seen_urls.insert(unique) {
                        collected.push(source);
                        if collected.len() >= max_sources {
                            break;
                        }
                    }
                }
            }
            Err(error) => {
                let message = format!("Error: {}", error.0);
                let _ = record_tool_call(
                    db,
                    "web_search",
                    &json!({"query": clean, "max_results": results_per_query}),
                    &message,
                    false,
                    conversation_id,
                    false,
                )
                .await;
                let _ = record_research_query(db, &clean, "", &message, conversation_id).await;
                send_correlated_tool_result(channel, &trace_id, &message);
            }
        }
    }
    SearchOutcome {
        sources: collected,
        offline,
        denied: None,
    }
}

fn clip(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

/// Section bodies must not contain their own headings (the builder adds them).
fn clean_body(body: &str) -> String {
    body.lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

fn assemble_markdown(
    sections: &[(String, String)],
    cited: &[(usize, &Source)],
    preface: Option<&str>,
) -> String {
    let mut md = String::new();
    if let Some(note) = preface {
        md.push_str(&format!("{note}\n\n"));
    }
    for (heading, body) in sections {
        md.push_str(&format!("## {heading}\n\n{}\n\n", clean_body(body)));
    }
    if !cited.is_empty() {
        md.push_str("## Sources\n\n");
        for (n, s) in cited {
            md.push_str(&format!("- [S{n}] {} — {}\n", s.title, s.url));
        }
    }
    md
}

pub(crate) fn turns_text(turns: &[(Role, String)]) -> String {
    turns
        .iter()
        .map(|(role, text)| {
            let who = if matches!(role, Role::User) {
                "User"
            } else {
                "Assistant"
            };
            format!("{who}: {}", clip(text, 800))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// ---------------------------------------------------------------------------------------------
// Workers and stage reporting
// ---------------------------------------------------------------------------------------------

/// Live progress chip for the UI (never stored in history).
pub(crate) fn stage(channel: &Channel<String>, name: &str, detail: &str) {
    let payload = json!({ "name": name, "detail": sanitize_marker_text(detail, 140) });
    let _ = channel.send(format!("\n[STAGE]{payload}[/STAGE]\n"));
}

/// One narrow SLM job. Thinking is off (workers need answers, not reasoning traces) and there
/// are no tools: nothing here depends on the model's tool-calling ability.
pub(crate) async fn worker(
    client: &ollama::Client,
    model_id: &str,
    role: &str,
    prompt: String,
    num_predict: u32,
    settings: &RuntimeSettings,
    capabilities: &ModelCapabilities,
    format_json: bool,
) -> Result<String, String> {
    // Stop pressed mid-pipeline: end this worker immediately so the turn unwinds quickly.
    if crate::providers::stop::requested() {
        return Err("Generation stopped by user.".to_string());
    }
    let mut params = settings.ollama_params(capabilities);

    // Internal pipeline workers need concise answers, not reasoning traces.
    // Explicitly disable thinking when the model advertises support for it.
    if capabilities.thinking_values.contains(&json!(false)) {
        params["think"] = json!(false);
    }

    params["num_predict"] =
        json!(num_predict.min(settings.clone().normalized().num_predict as u32));
    if format_json {
        params["format"] = json!("json");
    }
    let agent = client
        .agent(model_id)
        .preamble(role)
        .additional_params(params)
        .build();
    agent
        .prompt(prompt)
        .await
        .map(|s| strip_think(&s).trim().to_string())
        .map_err(|e| e.to_string())
}

async fn fail(
    channel: &Channel<String>,
    voice: &mut Option<VoiceModule>,
    message: String,
) -> String {
    stage(channel, "Stopped", "");
    let _ = channel.send(message.clone());
    speak(voice, "I could not complete that, sir.");
    message
}

/// Sources formatted for a model prompt, each clipped to its share of `max_chars`.
pub(crate) fn format_sources(sources: &[Source], max_chars: usize) -> String {
    if sources.is_empty() {
        return String::new();
    }
    let per = (max_chars / sources.len()).max(500);
    sources
        .iter()
        .enumerate()
        .map(|(i, s)| {
            format!(
                "[S{}] {} ({})\n{}",
                i + 1,
                s.title,
                s.url,
                clip(&s.content, per)
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Parse JSON emitted by a section writer into typed document blocks.
///
/// Small local models sometimes wrap a section under its heading (`{"background": ...}`),
/// return a JSON string containing JSON, or omit the explicit block `type`. Those are
/// representational mistakes rather than content errors, so this boundary normalizes the
/// common forms before the strict document validator sees them. Unknown/ambiguous structures
/// still fail and are sent back to the writer for a targeted retry.
fn parse_section_json(raw: &str) -> Result<Vec<DocumentBlock>, String> {
    let value = parse_model_json(raw)?;
    let values = extract_section_blocks(value, 0)?;
    if values.is_empty() || values.len() > 60 {
        return Err("section must contain 1–60 typed content blocks".to_string());
    }

    let blocks = values
        .into_iter()
        .map(normalize_document_block)
        .collect::<Result<Vec<_>, _>>()?;

    for block in &blocks {
        match block {
            DocumentBlock::Paragraph { text } | DocumentBlock::Quote { text }
                if text.trim().is_empty() =>
            {
                return Err("paragraph and quote blocks cannot be empty".to_string())
            }
            DocumentBlock::BulletList { items } | DocumentBlock::NumberedList { items }
                if items.is_empty()
                    || items.len() > 60
                    || items.iter().any(|x| x.trim().is_empty()) =>
            {
                return Err("list blocks must contain 1–60 non-empty items".to_string())
            }
            DocumentBlock::Table { headers, rows }
                if headers.is_empty()
                    || headers.len() > 10
                    || headers.iter().any(|h| h.trim().is_empty())
                    || rows.is_empty()
                    || rows.len() > 100
                    || rows.iter().any(|r| r.len() != headers.len()) =>
            {
                return Err(
                    "table block has invalid dimensions or inconsistent row widths".to_string(),
                )
            }
            _ => {}
        }
    }
    Ok(blocks)
}

/// Parse a complete JSON value, tolerating Markdown fences and short model preambles.
fn parse_model_json(raw: &str) -> Result<Value, String> {
    let mut cleaned = raw.trim();
    if let Some(after_fence) = cleaned.strip_prefix("```json") {
        cleaned = after_fence;
    } else if let Some(after_fence) = cleaned.strip_prefix("```") {
        cleaned = after_fence;
    }
    cleaned = cleaned.trim();
    if let Some(without_end) = cleaned.strip_suffix("```") {
        cleaned = without_end.trim();
    }

    if let Ok(value) = serde_json::from_str::<Value>(cleaned) {
        return decode_json_string(value, 0);
    }

    // Some models add a sentence before/after an otherwise valid JSON object. Prefer the
    // first object opener over '[' because prose may contain citation tags such as [S1].
    let start = cleaned
        .find('{')
        .or_else(|| cleaned.find('['))
        .ok_or_else(|| "section response does not contain a JSON object or array".to_string())?;
    let mut stream = serde_json::Deserializer::from_str(&cleaned[start..]).into_iter::<Value>();
    let value = stream
        .next()
        .ok_or_else(|| "section JSON is empty".to_string())?
        .map_err(|e| format!("section JSON is invalid: {e}"))?;
    decode_json_string(value, 0)
}

fn decode_json_string(value: Value, depth: usize) -> Result<Value, String> {
    if depth >= 3 {
        return Ok(value);
    }
    if let Value::String(encoded) = &value {
        let trimmed = encoded.trim();
        if trimmed.starts_with('{') || trimmed.starts_with('[') {
            if let Ok(nested) = serde_json::from_str::<Value>(trimmed) {
                return decode_json_string(nested, depth + 1);
            }
        }
    }
    Ok(value)
}

/// Pull the `blocks` array out of a strict response or a common heading-key wrapper.
fn extract_section_blocks(value: Value, depth: usize) -> Result<Vec<Value>, String> {
    if depth > 4 {
        return Err("section response is nested too deeply".into());
    }
    match value {
        Value::Array(values) => Ok(values),
        Value::String(text) => {
            let trimmed = text.trim();
            if trimmed.starts_with('{') || trimmed.starts_with('[') || trimmed.starts_with("```") {
                let nested = parse_model_json(trimmed)?;
                extract_section_blocks(nested, depth + 1)
            } else if trimmed.is_empty() {
                Err("section text cannot be empty".into())
            } else {
                Ok(vec![json!({"type": "paragraph", "text": trimmed})])
            }
        }
        Value::Object(mut object) => {
            if let Some(blocks) = object.remove("blocks") {
                return match blocks {
                    Value::Array(values) => Ok(values),
                    Value::String(encoded) => {
                        let nested = parse_model_json(&encoded)?;
                        extract_section_blocks(nested, depth + 1)
                    }
                    _ => Err("section 'blocks' must be an array".into()),
                };
            }

            // A model may return a block directly instead of wrapping it in {"blocks": [...] }.
            let is_direct_block = object.contains_key("type")
                || object.contains_key("text")
                || object.contains_key("content")
                || object.contains_key("paragraph")
                || object.contains_key("quote")
                || object.contains_key("items")
                || object.contains_key("headers")
                || object.contains_key("divider");
            if is_direct_block {
                return Ok(vec![Value::Object(object)]);
            }

            // Heading/title fields are metadata. A single other key is treated as the
            // model's accidental section wrapper, e.g. {"background": {"blocks": [...]}}.
            let metadata = [
                "heading",
                "title",
                "section",
                "section_name",
                "section_title",
                "name",
                "description",
                "summary",
                "metadata",
            ];
            let mut content_keys = object
                .keys()
                .filter(|key| !metadata.contains(&key.as_str()))
                .cloned()
                .collect::<Vec<_>>();
            if content_keys.len() == 1 {
                let key = content_keys.remove(0);
                let nested = object.remove(&key).expect("key came from object");
                return extract_section_blocks(nested, depth + 1);
            }
            Err(
                "section object must contain 'blocks' or one unambiguous section-content field"
                    .into(),
            )
        }
        _ => Err("section response must be a JSON object, array, or text".into()),
    }
}

fn normalize_document_block(value: Value) -> Result<DocumentBlock, String> {
    if let Value::String(text) = value {
        if text.trim().is_empty() {
            return Err("paragraph blocks cannot be empty".into());
        }
        return Ok(DocumentBlock::Paragraph { text });
    }

    let Value::Object(mut object) = value else {
        return Err("each section block must be an object or text string".into());
    };

    if let Some(type_value) = object
        .get("type")
        .and_then(Value::as_str)
        .map(str::to_owned)
    {
        let canonical_type = match type_value.to_ascii_lowercase().as_str() {
            "paragraph" | "text" => "paragraph",
            "bullet_list" | "bullets" | "bullet" | "unordered_list" | "unordered_bullets" => {
                "bullet_list"
            }
            "numbered_list" | "numbered" | "ordered_list" | "ordered" => "numbered_list",
            "quote" | "blockquote" => "quote",
            "table" => "table",
            "divider" | "horizontal_rule" | "hr" => "divider",
            other => return Err(format!("unsupported document block type '{other}'")),
        };
        object.insert("type".into(), Value::String(canonical_type.into()));
        return serde_json::from_value(Value::Object(object))
            .map_err(|e| format!("document block is invalid: {e}"));
    }

    // Infer the type only from an unambiguous set of structural fields. Cosmetic/metadata
    // keys are discarded here; the resulting canonical block is still deserialized strictly.
    if let Some(items) = object.get("items").cloned() {
        let list_kind = object
            .get("list_type")
            .or_else(|| object.get("style"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        let ordered = object
            .get("ordered")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || object
                .get("numbered")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            || matches!(
                list_kind.as_str(),
                "numbered" | "ordered" | "numbered_list" | "ordered_list"
            );
        let kind = if ordered {
            "numbered_list"
        } else {
            "bullet_list"
        };
        return serde_json::from_value(json!({"type": kind, "items": items}))
            .map_err(|e| format!("list block is invalid: {e}"));
    }

    if let (Some(headers), Some(rows)) = (object.get("headers"), object.get("rows")) {
        return serde_json::from_value(json!({"type": "table", "headers": headers, "rows": rows}))
            .map_err(|e| format!("table block is invalid: {e}"));
    }

    if object.get("divider").and_then(Value::as_bool) == Some(true) {
        return Ok(DocumentBlock::Divider);
    }

    if let Some(quote) = object.get("quote").and_then(Value::as_str) {
        return Ok(DocumentBlock::Quote {
            text: quote.to_string(),
        });
    }
    if let Some(paragraph) = object.get("paragraph").and_then(Value::as_str) {
        return Ok(DocumentBlock::Paragraph {
            text: paragraph.to_string(),
        });
    }
    if let Some(text) = object
        .get("text")
        .or_else(|| object.get("content"))
        .and_then(Value::as_str)
    {
        return Ok(DocumentBlock::Paragraph {
            text: text.to_string(),
        });
    }

    Err(
        "could not infer a document block type; expected text, items, headers/rows, or divider"
            .into(),
    )
}

#[allow(clippy::too_many_arguments)]
pub async fn run_pipeline(
    client: &ollama::Client,
    model_id: &str,
    deliverable: Deliverable,
    basis: Basis,
    message: &String,
    turns: &[(Role, String)],
    memories: &[String],
    settings: &RuntimeSettings,
    capabilities: &ModelCapabilities,
    db: &Surreal<Db>,
    conversation_id: Option<&str>,
    channel: &Channel<String>,
    voice: &mut Option<VoiceModule>,
) -> Result<String, String> {
    let user_id = crate::database::tool_calls::current_user_id();
    let role = crate::database::tool_calls::current_user_role();
    let can_create = crate::database::tool_calls::tool_access_allowed(
        db, "create_document", user_id.as_ref(), &role,
    ).await.unwrap_or(false);
    if !can_create {
        return Ok(fail(
            channel,
            voice,
            "Document generation is disabled or not permitted by administrator policy.".to_string(),
        ).await);
    }

    let prior: Option<String> = last_substantive_turn(turns).map(|t| t.to_string());
    let mut basis = basis;
    if basis == Basis::Conversation && prior.is_none() {
        // The earlier answer fell outside the history window: research instead of guessing.
        basis = Basis::Web;
    }

    // ---- 1. Planner -----------------------------------------------------------------------
    stage(channel, "Planning", "title, search queries and sections");
    let today = chrono::Local::now().format("%B %d, %Y").to_string();
    let facts = if memories.is_empty() {
        String::new()
    } else {
        let list: Vec<String> = memories
            .iter()
            .map(|m| format!("- {}", clip(m, 200)))
            .collect();
        format!("Known facts about the user:\n{}\n\n", list.join("\n"))
    };
    let conversation = if turns.is_empty() {
        "(none)".to_string()
    } else {
        turns_text(turns)
    };
    let defaults = DEFAULT_SECTIONS.join(", ");
    let plan_prompt = format!(
        "Today is {today}.\n\n{facts}Recent conversation:\n{conversation}\n\nLatest request: {message}\n\n\
         Plan the work. Reply in EXACTLY this format and nothing else:\n\
         TITLE: <short document title>\n\
         QUERY: <web search query>\n\
         QUERY: <web search query>\n\
         QUERY: <web search query>\n\
         SECTION: <section heading>\n\
         (4 to 7 SECTION lines)\n\n\
         Rules:\n\
         - If the latest request is a follow-up (for example 'make it more detailed'), the topic is the one from the conversation.\n\
         - Interpret \"last\", \"latest\" and \"most recent\" relative to today's date as the newest event already completed, not the next scheduled event. Do not default to an older edition just because it is more familiar.\n\
         - The 3 QUERY lines must be specific and cover different angles (what happened, decisions and outcomes, impact and analysis). Name the topic and the correct event year. Never put file formats or words like presentation, slides, PDF or Word in a query.\n\
         - The SECTION lines must cover exactly what the user asked for. If they did not say, choose 4 to 7 headings that suit this kind of document (for a research report, for example: {defaults})."
    );
    let plan_text = worker(
        client,
        model_id,
        "You are the planning agent of a writing team. You output only the requested format.",
        plan_prompt,
        settings.clone().normalized().num_predict.min(1536) as u32,
        settings,
        capabilities,
        false,
    )
    .await
    .map_err(|e| format!("Planning stage failed: {e}"))?;

    let mut plan = parse_plan(&plan_text);
    if let Some(current_queries) = latest_request_queries(message, &today) {
        plan.queries = current_queries;
    }
    if plan.sections.len() < 3 {
        plan.sections = DEFAULT_SECTIONS.iter().map(|s| s.to_string()).collect();
    }
    plan.queries = plan
        .queries
        .iter()
        .map(|q| sanitize_query(q))
        .filter(|q| !q.is_empty())
        .collect();
    if plan.queries.is_empty() {
        // Planner gave nothing usable: search with the user's own words, plus the previous
        // user message when the latest one is a short follow-up.
        let mut q = crate::providers::direct::extract_search_query(message);
        if q.split_whitespace().count() < 6 {
            if let Some((_, prev)) = turns.iter().rev().find(|(r, _)| matches!(r, Role::User)) {
                q = format!("{} {q}", clip(prev, 100));
            }
        }
        plan.queries.push(clip(&sanitize_query(&q), 120));
    }
    let title = plan
        .title
        .clone()
        .unwrap_or_else(|| "Research Report".to_string());

    // ---- 2. Facts: web research, the earlier answer, or the model's own knowledge -------------
    let mut sources: Vec<Source> = Vec::new();
    let mut notes: Vec<(usize, String)> = Vec::new();
    let mut offline_fallback = false;
    let notes_block: String;

    // Research is attempted before the evidence-source branch so an explicit OFFLINE response
    // can cleanly downgrade to a knowledge-based draft. Other empty/error outcomes still stop.
    if basis == Basis::Web {
        let first = search_sources(
            channel,
            "Researching",
            &plan.queries,
            RESULTS_PER_QUERY,
            MAX_SOURCES,
            db,
            conversation_id,
        )
        .await;
        if let Some(reason) = first.denied {
            return Ok(fail(channel, voice, reason).await);
        }
        let mut offline = first.offline;
        sources = first.sources;
        if sources.is_empty() && !offline {
            let retry = vec![
                sanitize_query(&title),
                sanitize_query(&format!("{title} overview")),
            ];
            let second = search_sources(
                channel,
                "Researching",
                &retry,
                RESULTS_PER_QUERY,
                MAX_SOURCES,
                db,
                conversation_id,
            )
            .await;
            if let Some(reason) = second.denied {
                return Ok(fail(channel, voice, reason).await);
            }
            offline |= second.offline;
            sources = second.sources;
        }
        if sources.is_empty() && offline {
            basis = Basis::Knowledge;
            offline_fallback = true;
            stage(channel, "Offline", "no live sources available; continuing with local knowledge and an explicit disclaimer");
        } else if sources.is_empty() {
            return Ok(fail(
                channel,
                voice,
                "I could not retrieve any readable web sources for this, sir, so I have stopped rather than invent a document. You can try again, or say \"write it from what you know\" and I will draft it without web sources, clearly marked as unsourced.".to_string(),
            ).await);
        }
    }

    match basis {
        Basis::Web => {
            // Extractors (SLM, one call per source)
            for (i, src) in sources.iter().enumerate() {
                stage(
                    channel,
                    "Reading",
                    &format!("source {}/{}: {}", i + 1, sources.len(), src.title),
                );
                let prompt = format!(
                    "Research goal: {message}\n\nSource: {} ({})\n\nText:\n{}\n\n\
                     Extract every fact relevant to the goal as concise bullet points, each starting with \"- \": \
                     who, what, when, where, decisions, figures, and stated consequences. Use only what the text says. \
                     If nothing is relevant, reply exactly: NONE",
                    src.title,
                    src.url,
                    clip(&src.content, SOURCE_CLIP_CHARS)
                );
                let facts = worker(
                    client,
                    model_id,
                    "You are a research assistant that extracts facts from one source. You never add outside knowledge.",
                    prompt,
                    500,
                    settings,
                    capabilities,
                    false,
                )
                .await
                .map_err(|e| format!("Reading stage failed: {e}"))?;
                if !facts.is_empty() && !facts.trim().eq_ignore_ascii_case("none") {
                    notes.push((i + 1, clip(&facts, NOTES_PER_SOURCE_CHARS)));
                }
            }
            if notes.is_empty() {
                return Ok(fail(
                    channel,
                    voice,
                    "The sources I retrieved contained nothing relevant, sir, so I have stopped rather than invent a document. Say \"write it from what you know\" if you would like an unsourced draft instead.".to_string(),
                )
                .await);
            }
            let joined: String = notes
                .iter()
                .map(|(n, facts)| format!("[S{n}] {}\n{facts}", sources[n - 1].title))
                .collect::<Vec<_>>()
                .join("\n\n");
            notes_block = clip(&joined, NOTES_CONTEXT_CHARS);
        }
        Basis::Conversation => {
            stage(channel, "Reading", "my earlier answer");
            notes_block = clip(prior.as_deref().unwrap_or(""), NOTES_CONTEXT_CHARS);
        }
        Basis::Knowledge => {
            notes_block = if memories.is_empty() {
                "(no user facts on record)".to_string()
            } else {
                let list: Vec<String> = memories
                    .iter()
                    .map(|m| format!("- {}", clip(m, 200)))
                    .collect();
                clip(&list.join("\n"), NOTES_CONTEXT_CHARS)
            };
        }
    }

    // ---- 3. Section writers (SLM, one call per section) -------------------------------------
    let (material_label, rules) = match basis {
        Basis::Web => (
            "Research notes (the ONLY facts you may use)",
            "- Cite the notes with their tags, like [S2], after key claims.\n- If the notes do not cover something, say it was not reported. Never invent facts.",
        ),
        Basis::Conversation => (
            "Source material (the ONLY facts you may use)",
            "- Use only the source material above; do not add facts that are not in it.\n- Do not use citation tags.",
        ),
        Basis::Knowledge => (
            "Background (user facts; otherwise rely on well-established knowledge)",
            "- Use only well-established knowledge and the user facts above; leave out any figure, date or name you are not sure of.\n- Do not use citation tags.",
        ),
    };
    let outline = plan.sections.join("; ");
    let mut written: Vec<(String, Vec<DocumentBlock>)> = Vec::new();
    for (i, heading) in plan.sections.iter().enumerate() {
        stage(
            channel,
            "Writing",
            &format!("section {}/{}: {heading}", i + 1, plan.sections.len()),
        );
        let base = format!(
            "{material_label}:\n{notes_block}\n\n\
             User request: {message}\nDocument title: {title}\nAll sections: {outline}\n\n\
             Write section \"{heading}\" as a JSON object with exactly one property: blocks. Never use the section heading as a JSON key (for example, do not return {{\"background\": ...}}); the heading is supplied separately by Atlas.\n\
             blocks is an array of typed objects. Allowed forms:\n\
             {{\"type\":\"paragraph\",\"text\":\"...\"}}\n\
             {{\"type\":\"bullet_list\",\"items\":[\"...\"]}}\n\
             {{\"type\":\"numbered_list\",\"items\":[\"...\"]}}\n\
             {{\"type\":\"quote\",\"text\":\"...\"}}\n\
             {{\"type\":\"table\",\"headers\":[\"...\"],\"rows\":[[\"...\"]]}}\n\
             {{\"type\":\"divider\"}}\n\
             Return valid JSON only. No Markdown fences, commentary, headings, or extra properties.\n\
             Use 2–5 substantial content blocks and aim for 100–300 words total. Prefer paragraphs and lists; use a table only when it improves comparison.\n\
             Use only the supplied material for facts. Do not invent names, dates, statistics, citations, or quotations.\n\
             Do not repeat material that belongs in other sections.\n{rules}"
        );
        let role = "You are a document section writer. You must return a valid JSON object matching the specified typed-block contract.";
        let mut section_result = None;
        let mut last_error = String::new();
        for attempt in 0..2 {
            let prompt = if attempt == 0 {
                base.clone()
            } else {
                format!(
                    "{base}\nYour previous response failed section validation: {last_error}.\n\
                     Repair the response and return ONLY this exact top-level shape: {{\"blocks\":[{{\"type\":\"paragraph\",\"text\":\"...\"}}]}}.\n\
                     Do not wrap the result in a property named after the section (such as \"background\"), and do not include heading/title fields.\n\
                     Every block must have an explicit type."
                )
            };
            let body = worker(
                client,
                model_id,
                role,
                prompt,
                900,
                settings,
                capabilities,
                true,
            )
            .await
            .map_err(|e| format!("Writing stage failed on '{heading}': {e}"))?;
            match parse_section_json(&body) {
                Ok(blocks) => {
                    section_result = Some(blocks);
                    break;
                }
                Err(e) => last_error = e,
            }
        }
        let blocks = section_result.ok_or_else(|| {
            format!("section '{heading}' did not produce valid document JSON: {last_error}")
        })?;
        written.push((heading.clone(), blocks));
    }

    let cited: Vec<(usize, &Source)> = notes.iter().map(|(n, _)| (*n, &sources[*n - 1])).collect();
    let preface = if offline_fallback {
        Some("*Note: Atlas was offline and could not retrieve live web sources. This draft uses general model knowledge and has not been checked against current sources.*")
    } else if basis == Basis::Knowledge {
        Some("*Note: written from general knowledge without web sources; please verify specific facts.*")
    } else {
        None
    };

    // ---- 4. Prepare typed JSON document specification --------------------------------------
    // Chat answers remain Markdown. Binary documents go straight from typed sections to the
    // fixed renderer; the former final Markdown-formatting generation is intentionally removed.
    let text_summary = written
        .iter()
        .map(|(heading, blocks)| {
            let lines = blocks
                .iter()
                .map(|b| match b {
                    DocumentBlock::Paragraph { text } | DocumentBlock::Quote { text } => {
                        text.clone()
                    }
                    DocumentBlock::BulletList { items } | DocumentBlock::NumberedList { items } => {
                        items.join("; ")
                    }
                    DocumentBlock::Table { headers, rows } => {
                        format!("{} ({} rows)", headers.join(" | "), rows.len())
                    }
                    DocumentBlock::Divider => String::new(),
                })
                .collect::<Vec<_>>()
                .join("\n\n");
            format!("## {heading}\n\n{lines}")
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    let source_text = cited
        .iter()
        .map(|(n, source)| format!("[S{n}] {} — {}", source.title, source.url))
        .collect::<Vec<_>>()
        .join("\n");
    let preface_text = preface.map(|p| format!("{p}\n\n")).unwrap_or_default();
    let markdown = format!("{preface_text}{text_summary}\n\n{source_text}");
    if deliverable == Deliverable::Chat {
        stage(channel, "Done", "");
        let answer = format!("# {title}\n\n{markdown}");
        let _ = channel.send(answer.clone());
        speak(voice, "The write-up is complete, sir.");
        return Ok(answer);
    }

    let spec = DocumentSpec {
        title: title.clone(),
        subtitle: if offline_fallback {
            Some("Prepared offline without live source verification.".to_string())
        } else if basis == Basis::Knowledge {
            Some("Prepared without live web sources; verify specific facts.".to_string())
        } else {
            None
        },
        sections: written
            .iter()
            .map(|(heading, body)| DocumentSection {
                heading: heading.clone(),
                blocks: body.clone(),
            })
            .collect(),
        sources: cited
            .iter()
            .map(|(n, source)| DocumentSource {
                label: format!("[S{n}]"),
                title: source.title.clone(),
                url: source.url.clone(),
            })
            .collect(),
    };
    spec.validate()?;

    // ---- 5. Deliver ---------------------------------------------------------------------------
    stage(
        channel,
        "Building",
        &format!("{} file from validated JSON", deliverable.ext()),
    );
    let trace_id = send_tool_start(
        channel,
        "create_document",
        &json!({ "title": title, "format": deliverable.ext() }),
    );
    let built = match document::build_document_spec(&spec, deliverable.ext(), None).await {
        Ok(b) => b,
        Err(e) => {
            let _ = record_tool_call(
                db,
                "create_document",
                &json!({"title":title,"format":deliverable.ext(),"document":spec}),
                &format!("Error: {e}"),
                false,
                conversation_id,
                false,
            )
            .await;
            send_correlated_tool_result(channel, &trace_id, &format!("Error: {e}"));
            return Ok(fail(
                channel,
                voice,
                format!(
                    "The draft was written, sir, but building the {} failed, so no file exists: {e}",
                    deliverable.ext()
                ),
            )
            .await);
        }
    };
    let _ = record_tool_call(
        db,
        "create_document",
        &json!({"title":title,"format":deliverable.ext(),"document":spec}),
        &built.tool_output,
        true,
        conversation_id,
        false,
    )
    .await;
    // The tool output carries the file-card marker; show it (it is short, unlike page text).
    send_correlated_tool_result(channel, &trace_id, &built.tool_output);

    stage(channel, "Done", "");
    let headings: Vec<&str> = written.iter().map(|(h, _)| h.as_str()).collect();
    let basis_note = if offline_fallback {
        "\n\nAtlas was offline; no live web sources could be checked. Please verify time-sensitive details.".to_string()
    } else {
        match basis {
            Basis::Web => format!("\n\nBuilt from {} web source(s).", cited.len()),
            Basis::Conversation => {
                "\n\nBuilt from my earlier answer; no new research was done.".to_string()
            }
            Basis::Knowledge => {
                "\n\nWritten without web sources, so please verify specific facts.".to_string()
            }
        }
    };
    let answer = format!(
        "The {} is ready, sir: **{title}**\n\nSaved to `{}`.\n\nSections: {}.{basis_note}",
        deliverable.noun(),
        built.path.to_string_lossy(),
        headings.join(", "),
    );
    let _ = channel.send(answer.clone());
    speak(voice, &format!("The {} is ready, sir.", deliverable.noun()));
    Ok(answer)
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
    fn detects_explicit_scraper_offline_marker() {
        assert!(is_offline_search_result(
            "OFFLINE: Atlas could not reach the internet."
        ));
        assert!(is_offline_search_result("offline: no connection"));
        assert!(!is_offline_search_result("No readable sources returned."));
    }

    #[test]
    fn parses_a_well_formed_plan() {
        let text = "TITLE: BRICS Summit 2026\nQUERY: brics summit 2026 outcomes\nQUERY: brics 2026 declaration\nSECTION: Key Takeaways\nSECTION: What Happened";
        let plan = parse_plan(text);
        assert_eq!(plan.title.as_deref(), Some("BRICS Summit 2026"));
        assert_eq!(plan.queries.len(), 2);
        assert_eq!(plan.sections, vec!["Key Takeaways", "What Happened"]);
    }

    #[test]
    fn parses_a_messy_plan() {
        let text = "Sure! Here you go:\n1. **TITLE:** \"BRICS 2026\"\n- QUERY: q one\n- query: q one\n* SECTION: A\n2) Section: B\nrandom line";
        let plan = parse_plan(text);
        assert_eq!(plan.title.as_deref(), Some("BRICS 2026"));
        assert_eq!(plan.queries, vec!["q one"]);
        assert_eq!(plan.sections, vec!["A", "B"]);
    }

    #[test]
    fn garbage_plan_is_empty() {
        assert_eq!(parse_plan("I cannot help with that."), WorkPlan::default());
    }

    const RESULTS: &str = "### Source 1: BRICS summit ends\n**URL:** https://a.example/x\n**Content:**\nLeaders met in Delhi.\nThey agreed on trade.\n\n---\n\n### Source 2: Error\nboom\n\n### Source 3: Analysis: what next\n**URL:** https://b.example/y\n**Content:**\nImpact on members.\n\n---\n\n";

    #[test]
    fn splits_search_results_into_sources() {
        let s = parse_sources(RESULTS);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].title, "BRICS summit ends");
        assert_eq!(s[0].url, "https://a.example/x");
        assert_eq!(s[0].content, "Leaders met in Delhi.\nThey agreed on trade.");
        assert_eq!(s[1].title, "Analysis: what next");
    }

    #[test]
    fn ui_summary_never_contains_page_text() {
        let summary = web_result_summary(RESULTS);
        assert!(summary.contains("BRICS summit ends"));
        assert!(summary.contains("https://a.example/x"));
        assert!(!summary.contains("Leaders met in Delhi"));
        assert_eq!(
            web_result_summary("nothing useful"),
            "No readable sources were returned."
        );
    }

    #[test]
    fn latest_event_queries_are_date_scoped_and_do_not_reuse_stale_planner_years() {
        let queries = latest_request_queries(
            "write a word report on the last G20 summit",
            "November 27, 2026",
        )
        .unwrap();
        assert_eq!(queries.len(), 3);
        assert!(queries.iter().all(|query| query.contains("G20 summit")));
        assert!(queries
            .iter()
            .all(|query| query.contains("November 27, 2026")));
        assert!(queries.iter().all(|query| !query.contains("2024")));
        assert!(
            latest_request_queries("write a report on the G20 summit", "November 27, 2026")
                .is_none()
        );
    }

    #[test]
    fn detects_deliverables() {
        assert_eq!(
            deliverable_from_text("give me the generated docx file"),
            Some(Deliverable::Docx)
        );
        assert_eq!(
            deliverable_from_text("make a PowerPoint"),
            Some(Deliverable::Pptx)
        );
        assert_eq!(
            deliverable_from_text("export as pdf"),
            Some(Deliverable::Pdf)
        );
        assert_eq!(
            deliverable_from_text("generate a ppt now"),
            Some(Deliverable::Pptx)
        );
        assert_eq!(deliverable_from_text("what is an apt package"), None);
        assert_eq!(deliverable_from_text("hello"), None);
        assert_eq!(
            deliverable_from_text("write a word report on the last G20 summit"),
            Some(Deliverable::Docx)
        );
        assert_eq!(
            looks_like_document_project("write a word report on the last G20 summit"),
            Some(Deliverable::Docx)
        );
        assert_eq!(
            looks_like_document_project("Draft an executive report on the brics summit 2026 and give me the generated docx file."),
            Some(Deliverable::Docx)
        );
        assert_eq!(looks_like_document_project("what is a docx"), None);
    }

    #[test]
    fn sanitizes_search_boilerplate_without_losing_topic() {
        assert_eq!(
            sanitize_query("Make a powerpoint presentation on history of the Linux kernel"),
            "history Linux kernel"
        );
        assert_eq!(
            sanitize_query("Fedora 44 previous version"),
            "Fedora 44 previous version"
        );
        assert!(!sanitize_query("create a pptx about Fedora 44").contains("pptx"));
    }

    #[test]
    fn markdown_assembly() {
        let src = Source {
            title: "T".into(),
            url: "https://x".into(),
            content: "c".into(),
        };
        let md = assemble_markdown(
            &[(
                "Summary".to_string(),
                "# Stray heading\nBody [S1]".to_string(),
            )],
            &[(1, &src)],
            None,
        );
        assert!(md.starts_with("## Summary\n\nBody [S1]"));
        assert!(!md.contains("Stray heading"));
        assert!(md.contains("- [S1] T — https://x"));
        let with_note =
            assemble_markdown(&[("A".to_string(), "b".to_string())], &[], Some("*Note*"));
        assert!(with_note.starts_with("*Note*\n\n## A"));
    }

    #[test]
    fn basis_follows_explicit_words_before_the_classifier() {
        let brics = "Draft an executive report on the brics summit 2026 and give me the generated docx file.";
        assert_eq!(choose_basis(brics, 0.9, false, false), Basis::Web);
        // Topic given, classifier says "no research": the topic marker still wins.
        assert_eq!(
            choose_basis(
                "make a presentation on the history of the Linux kernel",
                0.1,
                true,
                false
            ),
            Basis::Web
        );
        assert_eq!(
            choose_basis("generate a ppt now", 0.2, true, false),
            Basis::Conversation
        );
        assert_eq!(
            choose_basis(
                "Turn our conversation so far into a Word document.",
                0.1,
                true,
                false
            ),
            Basis::Conversation
        );
        assert_eq!(
            choose_basis(
                "write a cover letter for a data analyst job",
                0.1,
                false,
                false
            ),
            Basis::Knowledge
        );
        assert_eq!(
            choose_basis("write it from what you know", 0.9, true, false),
            Basis::Knowledge
        );
        assert_eq!(
            choose_basis("make it more elaborate", 0.2, false, true),
            Basis::Web
        );
        assert_eq!(
            choose_basis("do some research and make a docx", 0.0, true, false),
            Basis::Web
        );
    }

    #[test]
    fn queries_never_name_the_output_format() {
        assert_eq!(
            sanitize_query("Linux kernel history presentation slides"),
            "Linux kernel history"
        );
        assert_eq!(
            sanitize_query("solid-state batteries PDF"),
            "solid-state batteries"
        );
        assert_eq!(sanitize_query("pptx"), "pptx"); // never returns an empty query
        assert_eq!(sanitize_query("Word2Vec explained"), "Word2Vec explained");
        assert_eq!(sanitize_query("btrfs file system"), "btrfs file system");
    }

    #[test]
    fn follow_up_helpers_read_the_history() {
        let long = "A detailed earlier answer. ".repeat(30);
        let history = vec![
            msg(Role::User, "tell me about x"),
            msg(Role::Assistant, &long),
            msg(Role::User, "make a docx"),
            msg(Role::Assistant, "The report is ready, sir: **X**\n\nSaved to `/home/u/Documents/x_1.docx`.\n\nSections: A, B."),
            msg(Role::User, "try again"),
            msg(Role::Assistant, "I could not retrieve any readable web sources for this, sir."),
        ];
        // The failure notice and the "report is ready" summary are not source material.
        assert_eq!(
            last_substantive_answer(&history).as_deref(),
            Some(long.trim())
        );
        assert_eq!(last_file_type(&history), Some(Deliverable::Docx));
        assert_eq!(last_file_type(&history[..2]), None);
    }
    #[test]
    fn sanitize_query_removes_artifact_boilerplate_but_keeps_topic_words() {
        assert_eq!(
            sanitize_query("Make a powerpoint presentation on history of the Linux kernel"),
            "history of Linux kernel"
        );
        assert_eq!(
            sanitize_query("history of Linux kernel"),
            "history of Linux kernel"
        );
    }

    #[test]
    fn word_boundary_avoids_again_inside_against() {
        assert!(!is_revision_request("compare Fedora against Ubuntu"));
        assert!(is_revision_request("do it again with more detail"));
    }

    #[test]
    fn parses_strict_typed_document_section_json() {
        let blocks = parse_section_json(r#"{"blocks":[{"type":"paragraph","text":"Grounded text."},{"type":"bullet_list","items":["First","Second"]},{"type":"table","headers":["A","B"],"rows":[["1","2"]]}]}"#).unwrap();
        assert_eq!(blocks.len(), 3);
        assert!(parse_section_json(
            r#"{"blocks":[{"type":"paragraph","text":"ok","unexpected":1}]}"#
        )
        .is_err());
        assert!(parse_section_json(r#"{"blocks":[]}"#).is_err());
    }

    #[test]
    fn normalizes_heading_named_section_wrappers() {
        let blocks = parse_section_json(
            r#"{"background":{"blocks":[{"type":"paragraph","text":"Grounded background facts."}]}}"#,
        )
        .unwrap();
        assert!(
            matches!(&blocks[0], DocumentBlock::Paragraph { text } if text.contains("Grounded background"))
        );

        let blocks = parse_section_json(
            r#"{"heading":"Background","background":"The topic began with a documented event."}"#,
        )
        .unwrap();
        assert!(
            matches!(&blocks[0], DocumentBlock::Paragraph { text } if text.starts_with("The topic"))
        );
    }

    #[test]
    fn accepts_json_encoded_sections_and_infers_unambiguous_block_types() {
        let encoded = r#""{\"blocks\":[{\"text\":\"A paragraph without an explicit type.\"},{\"items\":[\"One\",\"Two\"]}]}""#;
        let blocks = parse_section_json(encoded).unwrap();
        assert_eq!(blocks.len(), 2);
        assert!(matches!(&blocks[0], DocumentBlock::Paragraph { .. }));
        assert!(matches!(&blocks[1], DocumentBlock::BulletList { .. }));
    }

    #[test]
    fn parses_fenced_json_with_a_short_model_preamble() {
        let blocks = parse_section_json(
            "Here is the section:\n```json\n{\"blocks\":[{\"text\":\"A complete paragraph from the supplied sources.\"}]}\n```",
        )
        .unwrap();
        assert_eq!(blocks.len(), 1);
        assert!(matches!(&blocks[0], DocumentBlock::Paragraph { .. }));
    }

    #[test]
    fn markdown_is_not_accepted_as_a_document_section_contract() {
        assert!(parse_section_json(
            "## Overview\n\nThis is Markdown, not the JSON document contract."
        )
        .is_err());
    }
}
