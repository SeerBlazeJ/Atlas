use crate::database::document_memory::{build_vector_store, save_memory_snippet};
use rig::tool::{Tool, ToolContext};
use serde::Deserialize;
use serde_json::Value;
use std::fmt;
use surrealdb::{engine::local::Db, Surreal};

#[derive(Deserialize)]
pub struct RememberArgs {
    pub fact: String,
    pub category: Option<String>,
}

#[derive(Debug)]
pub struct StringError(pub String);
impl fmt::Display for StringError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for StringError {}

pub struct RememberTool {
    pub db: Surreal<Db>,
}

impl RememberTool {
    /// Direct entry point used by the deterministic direct-call path: runs the tool without an
    /// agent loop or `ToolContext`. `Tool::call` delegates here, so behaviour is identical.
    pub async fn run(&self, args: RememberArgs) -> Result<String, StringError> {
        let category = args.category.unwrap_or_else(|| "explicit_user_fact".to_string());
        if args.fact.trim().is_empty() {
            return Err(StringError("I can't save an empty memory. Please provide the information to remember.".into()));
        }

        // Do not make tool registration depend on Ollama's embedding service being online.
        // Resolve the existing SurrealDB + Ollama vector store only when the tool is called,
        // and bound the write so a stalled embedding request cannot hang the agent turn.
        let store = build_vector_store(&self.db)
            .map_err(|e| StringError(format!("Memory storage is unavailable: {e}. Check that Ollama is running and nomic-embed-text is installed.")))?;
        tokio::time::timeout(
            std::time::Duration::from_secs(60),
            save_memory_snippet(&store, &category, args.fact.trim(), None),
        )
        .await
        .map_err(|_| StringError("Memory save timed out while generating embeddings. Check Ollama and try again.".into()))?
        .map_err(|e| StringError(format!("Memory could not be saved: {e}")))?;

        Ok(format!(
            "Successfully saved to long-term memory: '{}'",
            args.fact
        ))
    }
}

impl Tool for RememberTool {
    const NAME: &'static str = "remember_information";
    type Args = RememberArgs;
    type Output = String;
    type Error = StringError;

    async fn call(
        &self,
        _context: &mut ToolContext,
        args: Self::Args,
    ) -> Result<Self::Output, Self::Error> {
        self.run(args).await
    }

    fn description(&self) -> String {
        "Stores a user's explicitly stated fact, preference, or detail into long-term memory for future recall.".to_string()
    }

    fn parameters(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "fact": {
                    "type": "string",
                    "description": "The exact fact, preference, or context snippet to remember."
                },
                "category": {
                    "type": "string",
                    "description": "Category tag, e.g., 'preference', 'project', 'personal', 'identity'."
                }
            },
            "required": ["fact"]
        })
    }
}
