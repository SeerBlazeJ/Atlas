//! Rig-native descriptions for Atlas's built-in tool registry.
//!
//! These descriptions are only an index for choosing from the existing tools. The actual tool
//! implementations and the Phase 2 agent loop remain unchanged.
use rig::tool::{Tool, ToolEmbedding, ToolSet};
use surrealdb::engine::local::Db;
use surrealdb::Surreal;
use std::convert::Infallible;

macro_rules! impl_tool_embedding {
    ($tool:ty, $extra:expr) => {
        impl ToolEmbedding for $tool {
            type InitError = Infallible;
            type Context = ();
            type State = ();

            fn init(_: Self::State, _: Self::Context) -> Result<Self, Self::InitError> {
                Ok(Self)
            }

            fn embedding_docs(&self) -> Vec<String> {
                vec![format!(
                    "Atlas tool {}: {}. Retrieval intents and aliases: {}",
                    <$tool as Tool>::NAME,
                    self.description(),
                    $extra
                )]
            }

            fn context(&self) -> Self::Context {}
        }
    };
}

impl_tool_embedding!(crate::tools::command_exec::ExecuteCommandTool,
    "Run shell commands, inspect or manage Linux applications and packages, invoke build tools, and perform command-line operations. Use cautiously for state-changing commands.");
impl_tool_embedding!(crate::tools::command_exec::GetCommandHelpTool,
    "Explain command usage, flags, syntax, and safe invocation before a shell command.");
impl_tool_embedding!(crate::tools::python_exec::ExecutePythonTool,
    "Execute Python code or scripts, run calculations, process data, and test Python programs.");
impl_tool_embedding!(crate::tools::document::CreateDocumentTool,
    "Create structured DOCX, PDF, or PPTX documents and presentations from validated JSON document content.");
impl_tool_embedding!(crate::tools::document::GetDocumentTemplateTool,
    "Retrieve the required JSON schema, content structure, and generation instructions for DOCX, PDF, or PPTX document creation. Use before creating a document so content matches the builder contract.");
impl_tool_embedding!(crate::tools::file_ops::WriteFileTool,
    "Create or overwrite a text or source-code file at a requested path.");
impl_tool_embedding!(crate::tools::file_ops::ReadFileTool,
    "Read file contents for inspection, debugging, summarization, or understanding existing code and documents.");
impl_tool_embedding!(crate::tools::file_ops::ListDirTool,
    "List files and directories at a path to inspect project structure or locate files.");
impl_tool_embedding!(crate::tools::file_ops::FindFilesTool,
    "Search for files by name or pattern within a directory tree.");
impl_tool_embedding!(crate::tools::web::WebSearchTool,
    "Search the internet and retrieve web pages for current facts, research, citations, and source material.");
impl_tool_embedding!(crate::tools::firewall::FirewallTool,
    "Inspect or manage firewall status, rules, blocked addresses, and network access controls.");


/// Register every built-in Phase 2 tool in SurrealDB without contacting the embedding model.
/// Embeddings are populated lazily by the bounded retrieval path when an agent needs them.
pub async fn register_builtin_tool_catalog(db: &Surreal<Db>) -> Result<(), String> {
    let mut toolset = ToolSet::default();
    toolset.add_retrieved_tool(crate::tools::command_exec::ExecuteCommandTool);
    toolset.add_retrieved_tool(crate::tools::command_exec::GetCommandHelpTool);
    toolset.add_retrieved_tool(crate::tools::python_exec::ExecutePythonTool);
    toolset.add_retrieved_tool(crate::tools::document::CreateDocumentTool);
    toolset.add_retrieved_tool(crate::tools::document::GetDocumentTemplateTool);
    toolset.add_retrieved_tool(crate::tools::file_ops::WriteFileTool);
    toolset.add_retrieved_tool(crate::tools::file_ops::ReadFileTool);
    toolset.add_retrieved_tool(crate::tools::file_ops::ListDirTool);
    toolset.add_retrieved_tool(crate::tools::file_ops::FindFilesTool);
    toolset.add_retrieved_tool(crate::tools::web::WebSearchTool);
    toolset.add_retrieved_tool(crate::tools::firewall::FirewallTool);

    let mut entries = toolset
        .schemas()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|schema| {
            let tool_info = format!(
                "Atlas tool: {}\n{}",
                schema.name,
                schema.embedding_docs.join("\n")
            );
            let is_sudo = schema.name == "firewall_manager";
            (schema.name, tool_info, is_sudo)
        })
        .collect::<Vec<_>>();
    // The per-user reminder tool is attached to each agent turn with its authenticated user
    // scope (rather than added to the shared retrieval ToolSet), but its policy lives in this
    // persistent registry just like the other built-ins.
    entries.push((
        "manage_reminders".to_string(),
        "Atlas tool: manage_reminders\nCreate, list, semantically search, update, and delete the signed-in user's reminders; all writes are scoped to the authenticated user and reminder searches use RAG.".to_string(),
        false,
    ));
    crate::database::tool_calls::ensure_tool_catalog(db, &entries).await
}
