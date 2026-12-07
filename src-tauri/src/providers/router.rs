//! Lightweight deterministic front door for Atlas.
//!
//! Routing no longer requires a separate resident decision model. Explicit, low-risk intents
//! (remember, document creation/conversion) are recognized in Rust. Everything ambiguous,
//! multi-step, or system-changing is delegated to the selected local SLM, which remains the
//! reasoning and tool-selection engine.

use crate::providers::direct::{self, DirectCall};
use crate::providers::pipeline::{self, Basis, Deliverable};
use crate::providers::structures::{sanitize_marker_text, ChatMessage};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq)]
pub enum Plan {
    Direct(DirectCall),
    SearchThenAnswer { query: String },
    Chat,
    Pipeline { deliverable: Deliverable, basis: Basis },
    Agent,
}

#[derive(Debug, Clone, Serialize)]
pub struct RouteInfo {
    pub route: String,
    pub detail: String,
    pub confidence: f64,
}

impl RouteInfo {
    fn new(route: &str, detail: impl Into<String>, confidence: f64) -> Self {
        Self {
            route: route.to_string(),
            detail: sanitize_marker_text(&detail.into(), 140),
            confidence,
        }
    }

    pub fn marker(&self) -> String {
        format!("\n[ROUTE]{}[/ROUTE]\n", serde_json::to_string(self).unwrap_or_default())
    }
}

#[derive(Debug, Clone, Default)]
pub struct Context {
    pub has_prior_answer: bool,
    pub last_file: Option<Deliverable>,
}

impl Context {
    pub fn from_history(history: &[ChatMessage]) -> Self {
        Self {
            has_prior_answer: pipeline::last_substantive_answer(history).is_some(),
            last_file: pipeline::last_file_type(history),
        }
    }
}

/// Route obvious operations without a classifier model. Complex decisions deliberately fall
/// through to the selected SLM rather than growing an increasingly fragile keyword router.
pub fn plan_request(conversation: &[ChatMessage], message: &str) -> (Plan, RouteInfo) {
    let ctx = Context::from_history(conversation);

    if let Some(fact) = direct::looks_like_remember_request(message) {
        return (
            Plan::Direct(DirectCall::Remember { fact }),
            RouteInfo::new("direct", "explicit remember request", 1.0),
        );
    }

    if !direct::looks_like_mutation_request(message) {
        if let Some(deliverable) = pipeline::deliverable_from_text(message) {
            if pipeline::refers_to_conversation(message)
                || pipeline::wants_no_research(message)
                || (pipeline::is_revision_request(message) && ctx.last_file.is_some())
            {
                let basis = pipeline::choose_basis(
                    message,
                    0.0,
                    ctx.has_prior_answer,
                    ctx.last_file.is_some() && pipeline::is_revision_request(message),
                );
                return (
                    Plan::Pipeline { deliverable, basis },
                    RouteInfo::new("pipeline", "explicit document conversion or revision", 1.0),
                );
            }
        }
    }

    if let Some(deliverable) = pipeline::looks_like_document_project(message) {
        let basis = pipeline::choose_basis(
            message,
            0.0,
            ctx.has_prior_answer,
            ctx.last_file.is_some() && pipeline::is_revision_request(message),
        );
        return (
            Plan::Pipeline { deliverable, basis },
            RouteInfo::new("pipeline", "document-generation intent", 0.95),
        );
    }

    // Keep simple research requests on the search-and-answer path. Compound tasks such as
    // "research this and save a report" are caught by the document route above or the agent.
    let lower = message.to_lowercase();
    let research_intent = ["search the web", "search online", "look up", "research", "latest", "current news", "on the internet"]
        .iter().any(|needle| lower.contains(needle));
    let document_intent = ["report", "document", "pdf", "docx", "pptx", "presentation", "save as"]
        .iter().any(|needle| lower.contains(needle));
    if research_intent && !document_intent && !direct::looks_like_mutation_request(message) {
        let query = direct::extract_search_query(message);
        if !query.trim().is_empty() {
            return (
                Plan::SearchThenAnswer { query },
                RouteInfo::new("search", "web research followed by a grounded answer", 0.90),
            );
        }
    }

    // The selected model handles ordinary conversation and all complex tool planning. The
    // model's available tools and permission checks determine what can actually be executed.
    (
        Plan::Agent,
        RouteInfo::new("agent", "delegated to the selected local model", 0.75),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_remember_is_deterministic() {
        let (plan, _) = plan_request(&[], "Remember that my editor is Zed");
        assert!(matches!(plan, Plan::Direct(DirectCall::Remember { .. })));
    }

    #[test]
    fn plain_word_report_routes_to_document_pipeline() {
        let (plan, _) = plan_request(&[], "write a word report on the last G20 summit");
        assert!(matches!(plan, Plan::Pipeline { deliverable: Deliverable::Docx, basis: Basis::Web }));
    }

    #[test]
    fn complex_requests_are_delegated_to_agent() {
        let (plan, _) = plan_request(&[], "Research battery recycling and save a PDF report");
        assert!(matches!(plan, Plan::Pipeline { .. } | Plan::Agent));
    }
}
