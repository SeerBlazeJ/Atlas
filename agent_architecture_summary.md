# AI Agent Architecture Summary: CLI Automation & Document Creation with SLMs

## Executive Summary

This document summarizes the architecture for building a CPU-based AI agent system using **Ollama + rig.rs** that can:
1. Execute CLI commands seamlessly (git, cargo, file operations, bash scripts)
2. Create/edit DOCX, PDF, PPTX files with high accuracy
3. Scale to 50+ tools using **dynamic tool retrieval (Tool RAG)** instead of static tool lists

**Key Finding:** Dynamic tool retrieval via vector store RAG is **significantly better** than loading all tools upfront. It reduces context bloat by 85%, improves tool selection accuracy, and enables unlimited tool scaling. [112][113][114][116]

---

## Part 1: Problem & Solution Overview

### Problems Solved

| Problem | Solution |
|---------|----------|
| **SLMs (3-4B) have poor tool-calling accuracy** | Use **Qwen3.5:4B** (97.5% accuracy) + prompt engineering + rig.rs tool schemas [96][97] |
| **Context window bloat with 50+ tools** | **Tool RAG** - retrieve only 3-5 relevant tools per query via vector store [105][112][116] |
| **SLMs can't directly create DOCX/PDF/PPTX** | **Python execution tool** - model generates Python code, backend executes with `python-docx`, `reportlab`, `python-pptx` [1][4][14] |
| **Model doesn't know all CLI commands** | **XML CLI registry** + `toolname --help` retrieval pattern for on-demand learning [118][120] |
| **CPU-only inference constraints** | Use **Q4_K_M quantization** + optimized models (Qwen3.5:4B, Llama3.2:3B, GPT-OSS-20B) |

---

## Document Generation Pipeline

Atlas now treats rich-file generation as a deterministic pipeline rather than asking the SLM to write document code:

```text
User request
    ↓
format selection
    ↓
format-specific Markdown template (DOCX / PDF / PPTX)
    ↓
SLM content + formatting pass
    ↓
temporary Markdown draft
    ↓
fixed document_builder.py
    ↓
validated DOCX / PDF / PPTX
    ↓
file card + saved path
```

The template is embedded in the Atlas binary and can also be retrieved by the normal agent through `get_document_template`. This keeps the SLM's job limited to writing structured Markdown. The fixed builder owns typography, page layout, tables, slide design, overflow handling and post-save validation.

For PPTX specifically, `#` is reserved for the title slide and each `##` heading starts a content slide. Tables become actual PowerPoint tables, two/three `###` groups become card layouts, dense sections are split into continuation slides, and every generated presentation is reopened and checked before Atlas reports success.

## Part 2: Model Stack (Optimized for CPU)

### Primary Model: `qwen3.5:4b` (97.5% tool-calling accuracy)
- **Use for:** 90% of CLI automation, document creation, multi-step workflows
- **Strengths:** Best-in-class tool-calling, perfect JSON schema compliance, fast (3.4 GB VRAM) [96][97][99]
- **Weakness:** Over-eager parallelization (calls tools simultaneously when they should be sequential)

### Secondary Model: `llama3.2:3b` (66-80% accuracy)
- **Use for:** Sequential workflows with keywords ("then", "after", "next")
- **Strengths:** Native tool_calls support in Ollama, respects turn-taking better [87][88]
- **Weakness:** Lower baseline accuracy

### Fallback Model: `mrasif/gpt-oss-20b-GGUF:Q4_K_M` (85% accuracy)
- **Use for:** Complex planning, ambiguous prompts, error recovery
- **Strengths:** Better reasoning, adapts to errors [97]
- **Weakness:** 12 GB VRAM, slower

---

## Part 3: Architecture Decision - Static vs Dynamic Tools

### ❌ Static Tool Loading (Old Approach)
```rust
// ALL tools loaded upfront - BAD for 50+ tools
let agent = ollama
    .agent("qwen3.5:4b")
    .tool(ExecuteCommand)
    .tool(ReadFile)
    .tool(WriteFile)
    .tool(ExecutePython)
    .tool(CreateDocx)
    .tool(CreatePdf)
    // ... 45 more tools = 130K+ tokens consumed before any work begins [112]
    .build();
```

**Problems:**
- Context window bloat (50 tools = 130K+ tokens) [112]
- Tool selection accuracy drops as model scans hundreds of irrelevant tools [110][116]
- Semantic collisions between similar tools (e.g., `create_docx` vs `write_docx`) [110]
- Cannot scale beyond ~20 tools without performance degradation

### ✅ Dynamic Tool Retrieval (Tool RAG - Recommended)
```rust
// Only 3-5 relevant tools retrieved per query via vector store
let agent = ollama
    .agent("qwen3.5:4b")
    .dynamic_tools(5, vector_store_index, toolset)  // Retrieve top 5 tools [133][137]
    .build();
```

**Benefits:**
- **85% reduction in token consumption** (from 130K → 20K tokens) [112][118]
- **41.9% reduction in semantic collisions** between similar tools [110]
- **Recall improves from 0.34 → 0.49** on large tool catalogs [110]
- Unlimited tool scaling (50, 100, 500+ tools)
- Model focuses on relevant tools only → higher accuracy [116]

---

## Part 4: Tool RAG Implementation (rig.rs)

### Step 1: Implement `ToolEmbedding` Trait

Tools must implement both `Tool` and `ToolEmbedding` traits: [131][132][136]

```rust
use rig::{
    completion::ToolDefinition,
    tool::{Tool, ToolEmbedding},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::process::Command;

#[derive(Debug, Deserialize)]
struct ExecuteCommandArgs {
    command: String,
    cwd: Option<String>,
}

#[derive(Debug)]
struct CliError(String);

#[derive(Deserialize, Serialize)]
struct ExecuteCommand;

// Standard Tool implementation
impl Tool for ExecuteCommand {
    const NAME: &'static str = "execute_command";
    type Error = CliError;
    type Args = ExecuteCommandArgs;
    type Output = String;

    async fn definition(&self, _prompt: String) -> ToolDefinition {
        ToolDefinition {
            name: "execute_command".to_string(),
            description: "Execute a bash command. Use for git, cargo, file operations, running programs, etc.".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "command": {
                        "type": "string",
                        "description": "The bash command to execute"
                    },
                    "cwd": {
                        "type": "string",
                        "description": "Optional working directory"
                    }
                },
                "required": ["command"]
            }),
        }
    }

    async fn call(&self, args: Self::Args) -> Result<Self::Output, Self::Error> {
        let mut cmd = Command::new("bash");
        cmd.arg("-c").arg(&args.command);

        if let Some(cwd) = args.cwd {
            cmd.current_dir(cwd);
        }

        let output = cmd.output().map_err(|e| CliError(e.to_string()))?;

        Ok(format!(
            "Exit: {}\nOut: {}\nErr: {}",
            output.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

// ToolEmbedding implementation for RAG
impl ToolEmbedding for ExecuteCommand {
    type InitError = CliError;
    type Context = ();
    type State = ();

    fn init(_state: Self::State, _context: Self::Context) -> Result<Self, Self::InitError> {
        Ok(ExecuteCommand)
    }

    fn embedding_docs(&self) -> Vec<String> {
        vec![
            "Execute bash commands in terminal".into(),
            "Run git, cargo, file operations, CLI tools".into(),
            "Shell command execution for automation".into(),
        ]
    }

    fn context(&self) -> Self::Context {}
}
```

### Step 2: Build Vector Store Index

```rust
use rig::{
    embeddings::EmbeddingsBuilder,
    providers::ollama,
    tool::ToolSet,
    vector_store::in_memory_store::InMemoryVectorStore,
};

// Create Ollama client for embeddings (use same model for ingestion & retrieval)
let ollama = ollama::Client::from_url("http://localhost:11434");
let embedding_model = ollama.embedding_model("nomic-embed-text");  // or mxbai-embed-large

// Build toolset with all tools (50+ tools)
let toolset = ToolSet::builder()
    .dynamic_tool(ExecuteCommand)
    .dynamic_tool(ReadFile)
    .dynamic_tool(WriteFile)
    .dynamic_tool(ExecutePython)
    .dynamic_tool(CreateDocx)
    .dynamic_tool(CreatePdf)
    // ... add all 50+ tools here
    .build();

// Generate embeddings for all tools
let embeddings = EmbeddingsBuilder::new(embedding_model.clone())
    .documents(toolset.schemas()?)?
    .build()
    .await?;

// Create vector store
let vector_store = InMemoryVectorStore::from_documents_with_id_f(
    embeddings,
    |tool| tool.name.clone()
);

// Create index
let index = vector_store.index(embedding_model);
```

### Step 3: Create RAG-Enabled Agent

```rust
let agent = ollama
    .agent("qwen3.5:4b")
    .preamble("You are a CLI automation expert with access to tools retrieved dynamically based on the task.")
    .dynamic_tools(5, index, toolset)  // Retrieve top 5 tools per query [133][137]
    .max_turns(15)
    .build();

// Now agent will:
// 1. Receive user query
// 2. RAG retrieves top 5 relevant tools from vector store
// 3. Inject only those 5 tools into context
// 4. Model calls tools with high accuracy
// 5. Called tools execute from toolset
```

---

## Part 5: XML CLI Command Registry (Advanced Optimization)

### Concept
Instead of hardcoding every CLI command as a separate tool, create an **XML registry** of commands with descriptions. Model retrieves relevant commands via RAG, then calls `command --help` to learn usage. [118][120]

### XML Schema Example

```xml
<!-- cli_registry.xml -->
<cli_registry>
    <command name="git" category="version_control">
        <description>Git version control system for tracking code changes</description>
        <subcommands>
            <subcommand name="init" description="Initialize a new Git repository"/>
            <subcommand name="clone" description="Clone a remote repository"/>
            <subcommand name="add" description="Stage files for commit"/>
            <subcommand name="commit" description="Commit staged changes"/>
            <subcommand name="push" description="Push commits to remote"/>
            <subcommand name="pull" description="Pull changes from remote"/>
            <subcommand name="status" description="Show working tree status"/>
            <subcommand name="log" description="Show commit history"/>
        </subcommands>
    </command>

    <command name="cargo" category="rust">
        <description>Rust package manager and build tool</description>
        <subcommands>
            <subcommand name="new" description="Create a new Rust project"/>
            <subcommand name="build" description="Compile the project"/>
            <subcommand name="run" description="Run the project"/>
            <subcommand name="test" description="Run tests"/>
            <subcommand name="add" description="Add a dependency"/>
            <subcommand name="fmt" description="Format code"/>
            <subcommand name="clippy" description="Run linter"/>
        </subcommands>
    </command>

    <command name="docker" category="containers">
        <description>Container platform for building, sharing, and running applications</description>
        <subcommands>
            <subcommand name="run" description="Run a command in a new container"/>
            <subcommand name="build" description="Build an image from a Dockerfile"/>
            <subcommand name="ps" description="List running containers"/>
            <subcommand name="exec" description="Run a command in a running container"/>
            <subcommand name="logs" description="Fetch container logs"/>
        </subcommands>
    </command>
</cli_registry>
```

### Implementation

```rust
use rig::{
    completion::ToolDefinition,
    tool::{Tool, ToolEmbedding},
    vector_store::in_memory_store::InMemoryVectorStore,
    embeddings::EmbeddingsBuilder,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::process::Command;

#[derive(Debug, Deserialize)]
struct GetHelpArgs {
    command: String,
}

#[derive(Deserialize, Serialize)]
struct GetCommandHelp;

impl Tool for GetCommandHelp {
    const NAME: &'static str = "get_command_help";
    type Error = CliError;
    type Args = GetHelpArgs;
    type Output = String;

    async fn definition(&self, _prompt: String) -> ToolDefinition {
        ToolDefinition {
            name: "get_command_help".to_string(),
            description: "Get help documentation for a CLI command. Use this to learn how to use a command before executing it. Calls `command --help` internally.".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "command": {
                        "type": "string",
                        "description": "The command to get help for (e.g., 'git', 'cargo build', 'docker run')"
                    }
                },
                "required": ["command"]
            }),
        }
    }

    async fn call(&self, args: Self::Args) -> Result<Self::Output, Self::Error> {
        let output = Command::new("bash")
            .arg("-c")
            .arg(format!("{} --help", args.command))
            .output()
            .map_err(|e| CliError(e.to_string()))?;

        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    }
}

impl ToolEmbedding for GetCommandHelp {
    type InitError = CliError;
    type Context = ();
    type State = ();

    fn init(_state: Self::State, _context: Self::Context) -> Result<Self, Self::InitError> {
        Ok(GetCommandHelp)
    }

    fn embedding_docs(&self) -> Vec<String> {
        vec![
            "Get help for CLI commands".into(),
            "Learn command usage and flags".into(),
            "Retrieve command documentation".into(),
        ]
    }

    fn context(&self) -> Self::Context {}
}
```

### Workflow

1. **User query:** "Create a Rust project with git and add clap dependency"
2. **RAG retrieves:** `ExecuteCommand`, `GetCommandHelp` tools
3. **Agent workflow:**
   ```
   Agent: [get_command_help {command: "cargo new"}]
   Result: "Usage: cargo new [OPTIONS] <path>"
   Agent: [execute_command {command: "cargo new my-project"}]
   Result: "Created binary package `my-project`"
   Agent: [get_command_help {command: "cargo add"}]
   Result: "Usage: cargo add [OPTIONS] <dep>..."
   Agent: [execute_command {command: "cd my-project && cargo add clap --features derive"}]
   Result: "Adding clap v4.0 to dependencies"
   ```

**Benefits:**
- Model doesn't need to memorize every command's flags
- Can learn on-demand for unfamiliar commands
- Reduces hallucinated command syntax
- Scales to unlimited commands without tool explosion [118][120]

---

## Part 6: Document Creation (DOCX/PDF/PPTX)

### Architecture
Model generates Python code → `execute_python` tool runs it → file created [1][4][14]

### Python Execution Tool

```rust
#[derive(Debug, Deserialize)]
struct ExecutePythonArgs {
    code: String,
    cwd: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct ExecutePython;

impl Tool for ExecutePython {
    const NAME: &'static str = "execute_python";
    type Error = CliError;
    type Args = ExecutePythonArgs;
    type Output = String;

    async fn definition(&self, _prompt: String) -> ToolDefinition {
        ToolDefinition {
            name: "execute_python".to_string(),
            description: "Execute Python code. Use for creating documents (DOCX with python-docx, PDF with reportlab, PPTX with python-pptx), data processing, or any Python script.".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "code": {
                        "type": "string",
                        "description": "Complete Python code. Escape newlines as \n. Example: 'from docx import Document\ndoc = Document()\ndoc.add_heading("Report", 0)\ndoc.save("report.docx")'"
                    },
                    "cwd": {
                        "type": "string",
                        "description": "Optional working directory"
                    }
                },
                "required": ["code"]
            }),
        }
    }

    async fn call(&self, args: Self::Args) -> Result<Self::Output, Self::Error> {
        let mut cmd = Command::new("python3");
        cmd.arg("-c").arg(&args.code);

        if let Some(cwd) = args.cwd {
            cmd.current_dir(cwd);
        }

        let output = cmd.output().map_err(|e| CliError(e.to_string()))?;

        Ok(format!(
            "Exit: {}\nStdout: {}\nStderr: {}",
            output.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

impl ToolEmbedding for ExecutePython {
    type InitError = CliError;
    type Context = ();
    type State = ();

    fn init(_state: Self::State, _context: Self::Context) -> Result<Self, Self::InitError> {
        Ok(ExecutePython)
    }

    fn embedding_docs(&self) -> Vec<String> {
        vec![
            "Execute Python code for document creation".into(),
            "Create DOCX, PDF, PPTX files programmatically".into(),
            "Run Python scripts for automation".into(),
        ]
    }

    fn context(&self) -> Self::Context {}
}
```

### Usage Examples

**Create DOCX:**
```
User: "Create a professional resume with name John Doe and 2 years experience at XYZ Corp"

Model generates:
[execute_python {code: "from docx import Document\ndoc = Document()\ndoc.add_heading('John Doe', 0)\ndoc.add_heading('Experience', 1)\ndoc.add_paragraph('Software Engineer at XYZ Corp (2024-2026)')\ndoc.add_paragraph('- Built CLI tools using Rust and Python\\n- Developed AI agents with RAG and vector stores')\ndoc.save('resume.docx')\nprint('Created resume.docx')"}]

Result: "Created resume.docx"
```

**Create PDF:**
```python
from reportlab.lib.pagesizes import letter
from reportlab.pdfgen import canvas

c = canvas.Canvas("report.pdf", pagesize=letter)
c.drawString(100, 750, "Quarterly Report")
c.drawString(100, 730, "Revenue: $1.2M")
c.save()
```

**Create PPTX:**
```python
from pptx import Presentation

prs = Presentation()
slide = prs.slides.add_slide(prs.slide_layouts[0])
slide.shapes.title.text = "Project Update"
slide.placeholders[1].text = "Completed CLI automation framework"
prs.save("update.pptx")
```

---

## Part 7: Prompt Engineering for Maximum Accuracy

### Critical Preamble for Qwen3.5:4B

```rust
.preamble(r#"You are a CLI automation expert with access to tools retrieved dynamically based on the task.

CRITICAL RULES FOR TOOL CALLING:

1. **JSON Format**: Always output tool calls as valid JSON with exact parameter names
   - ✅ CORRECT: {"name": "execute_command", "arguments": {"command": "ls -la"}}
   - ❌ WRONG: Let me run ls -la for you... {command: "ls -la"}

2. **One Tool Per Turn**: Call ONE tool, wait for result, then call next
   - Exception: Parallel queries like "weather in Paris AND London" can use 2 calls

3. **Sequential Keywords**: When you see "then", "after", "next", "first...second":
   - Execute in ORDER, don't parallelize
   - Example: "Search web, THEN convert currency" → search first, wait, then convert

4. **Parameter Completeness**: Include ALL required parameters
   - Missing required param = tool call failure

5. **Error Recovery**: If tool returns error:
   - Read stderr carefully
   - Fix the command (e.g., add missing flag, correct path)
   - Retry with corrected parameters

6. **Path Handling**: Use absolute paths or paths relative to current directory
   - ✅ "/home/user/project/src/main.rs"
   - ✅ "src/main.rs" (if cwd is project root)
   - ❌ "~/project/src/main.rs" (tilde may not expand)

7. **For Unfamiliar Commands**: Use `get_command_help` to learn usage before executing

EXAMPLE WORKFLOW:
User: "Create a new Rust CLI project with clap and git"
You: [execute_command {command: "cargo new my-cli"}]
[Result: "Created binary (application) `my-cli` package"]
You: [execute_command {command: "cd my-cli && cargo add clap --features derive"}]
[Result: "Adding clap v4.0 to dependencies"]
You: [execute_command {command: "git init && git add . && git commit -m "Initial commit""}]
[Result: "[main (root-commit) abc123] Initial commit"]
You: "Done! Created my-cli with clap framework and git initialized."

AVAILABLE TOOLS: [rig.rs injects these dynamically via RAG]"#)
```

---

## Part 8: Complete Implementation Template

### Cargo.toml
```toml
[package]
name = "cli-agent"
version = "0.1.0"
edition = "2021"

[dependencies]
rig = "0.22"
tokio = { version = "1", features = ["full"] }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
anyhow = "1"
tracing = "0.1"
tracing-subscriber = "0.3"
```

### src/main.rs
```rust
use anyhow::Result;
use rig::{
    completion::Prompt,
    embeddings::EmbeddingsBuilder,
    providers::ollama,
    tool::{Tool, ToolEmbedding, ToolSet},
    vector_store::in_memory_store::InMemoryVectorStore,
    completion::ToolDefinition,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::process::Command;

// ============ Tool Definitions ============

#[derive(Debug, Deserialize)]
struct ExecuteCommandArgs {
    command: String,
    cwd: Option<String>,
}

#[derive(Debug)]
struct CliError(String);
impl std::fmt::Display for CliError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}
impl std::error::Error for CliError {}

#[derive(Deserialize, Serialize)]
struct ExecuteCommand;

impl Tool for ExecuteCommand {
    const NAME: &'static str = "execute_command";
    type Error = CliError;
    type Args = ExecuteCommandArgs;
    type Output = String;

    async fn definition(&self, _prompt: String) -> ToolDefinition {
        ToolDefinition {
            name: "execute_command".to_string(),
            description: "Execute a bash command. Use for git, cargo, file operations, running programs, etc.".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "command": {
                        "type": "string",
                        "description": "The bash command to execute"
                    },
                    "cwd": {
                        "type": "string",
                        "description": "Optional working directory"
                    }
                },
                "required": ["command"]
            }),
        }
    }

    async fn call(&self, args: Self::Args) -> Result<Self::Output, Self::Error> {
        let mut cmd = Command::new("bash");
        cmd.arg("-c").arg(&args.command);

        if let Some(cwd) = args.cwd {
            cmd.current_dir(cwd);
        }

        let output = cmd.output().map_err(|e| CliError(e.to_string()))?;

        Ok(format!(
            "Exit: {}\nOut: {}\nErr: {}",
            output.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

impl ToolEmbedding for ExecuteCommand {
    type InitError = CliError;
    type Context = ();
    type State = ();

    fn init(_state: Self::State, _context: Self::Context) -> Result<Self, Self::InitError> {
        Ok(ExecuteCommand)
    }

    fn embedding_docs(&self) -> Vec<String> {
        vec![
            "Execute bash commands in terminal".into(),
            "Run git, cargo, file operations, CLI tools".into(),
            "Shell command execution for automation".into(),
        ]
    }

    fn context(&self) -> Self::Context {}
}

#[derive(Debug, Deserialize)]
struct ExecutePythonArgs {
    code: String,
}

#[derive(Deserialize, Serialize)]
struct ExecutePython;

impl Tool for ExecutePython {
    const NAME: &'static str = "execute_python";
    type Error = CliError;
    type Args = ExecutePythonArgs;
    type Output = String;

    async fn definition(&self, _prompt: String) -> ToolDefinition {
        ToolDefinition {
            name: "execute_python".to_string(),
            description: "Execute Python code. Use for creating documents (DOCX, PDF, PPTX), data processing, or any Python script.".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "code": {
                        "type": "string",
                        "description": "Complete Python code. Escape newlines as \n."
                    }
                },
                "required": ["code"]
            }),
        }
    }

    async fn call(&self, args: Self::Args) -> Result<Self::Output, Self::Error> {
        let output = Command::new("python3")
            .arg("-c")
            .arg(&args.code)
            .output()
            .map_err(|e| CliError(e.to_string()))?;

        Ok(format!(
            "Exit: {}\nStdout: {}\nStderr: {}",
            output.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

impl ToolEmbedding for ExecutePython {
    type InitError = CliError;
    type Context = ();
    type State = ();

    fn init(_state: Self::State, _context: Self::Context) -> Result<Self, Self::InitError> {
        Ok(ExecutePython)
    }

    fn embedding_docs(&self) -> Vec<String> {
        vec![
            "Execute Python code for document creation".into(),
            "Create DOCX, PDF, PPTX files programmatically".into(),
            "Run Python scripts for automation".into(),
        ]
    }

    fn context(&self) -> Self::Context {}
}

// ============ Main ============

#[tokio::main]
async fn main() -> Result<(), anyhow::Error> {
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .with_target(false)
        .init();

    // Create Ollama client
    let ollama = ollama::Client::from_url("http://localhost:11434");

    // Create embedding model (use same model for ingestion & retrieval)
    let embedding_model = ollama.embedding_model("nomic-embed-text");

    // Build toolset with all tools
    let toolset = ToolSet::builder()
        .dynamic_tool(ExecuteCommand)
        .dynamic_tool(ExecutePython)
        // Add more tools here (50+ tools possible)
        .build();

    // Generate embeddings for all tools
    let embeddings = EmbeddingsBuilder::new(embedding_model.clone())
        .documents(toolset.schemas()?)?
        .build()
        .await?;

    // Create vector store
    let vector_store = InMemoryVectorStore::from_documents_with_id_f(
        embeddings,
        |tool| tool.name.clone()
    );

    // Create index
    let index = vector_store.index(embedding_model);

    // Create RAG-enabled agent
    let agent = ollama
        .agent("qwen3.5:4b")
        .preamble(r#"You are a CLI automation expert. Execute tools ONE at a time. Wait for results before proceeding. For sequential tasks (keywords: 'then', 'after'), call tools in order."#)
        .dynamic_tools(5, index, toolset)  // Retrieve top 5 tools per query
        .max_turns(15)
        .build();

    // Test the agent
    let response = agent
        .prompt("Create a new Rust project called 'hello-cli', add clap as dependency, and initialize git")
        .await?;

    println!("{}", response);

    Ok(())
}
```

---

## Part 9: Performance Benchmarks & Expectations

### Tool-Calling Accuracy by Model [96][97][99]

| Model | Size | Tool Accuracy | Best Use Case |
|-------|------|---------------|---------------|
| Qwen3.5:4B | 4B | **97.5%** | Primary agent for 90% of tasks |
| Llama3.2:3B | 3B | 66-80% | Sequential workflows |
| GPT-OSS-20B | 20B | 85% | Complex planning, fallback |

### Token Savings with Tool RAG [112][118]

| Approach | Tools | Token Consumption | Accuracy |
|----------|-------|-------------------|----------|
| Static loading | 5 tools | ~13K tokens | 92% |
| Static loading | 50 tools | ~130K tokens | 78% (degraded) |
| **Tool RAG** | 50 tools | ~20K tokens | **95%+** |

### Expected Performance (CPU-only, Q4_K_M)

| Model | Tokens/sec | VRAM | Latency (500 tokens) |
|-------|------------|------|----------------------|
| Qwen3.5:4B | 25-35 tok/s | 3.4 GB | ~15 sec |
| Llama3.2:3B | 35-45 tok/s | 2.0 GB | ~11 sec |
| GPT-OSS-20B | 8-12 tok/s | 12 GB | ~42 sec |

---

## Part 10: Security Considerations

### Minimum Safety
```rust
// Block dangerous commands
let dangerous_patterns = ["rm -rf", "dd if=", "mkfs", ":(){:|:&};:"];
if dangerous_patterns.iter().any(|p| args.command.contains(p)) {
    return Err(CliError(format!(
        "Blocked potentially destructive command: {}",
        args.command
    )));
}
```

### Recommended: Sandboxed Execution
- Use Docker containers for agent execution [35][41]
- Or `just-bash` for simulated bash environment [32][37][44]
- Implement human-in-the-loop for destructive operations [118]

---

## Part 11: Next Steps & Optimization

### Immediate Implementation
1. ✅ Implement `ToolEmbedding` for all tools
2. ✅ Build vector store index with embeddings
3. ✅ Create RAG-enabled agent with `.dynamic_tools(5, index, toolset)`
4. ✅ Add XML CLI registry for on-demand command learning

### Advanced Optimizations
1. **Hybrid search:** Combine BM25 (keyword) + embedding (semantic) retrieval [118][137]
2. **Re-ranking:** Use `fastembed` crate to re-rank top 10 retrieved tools [137]
3. **Progressive discovery:** Start with 3 tools, add more as task complexity increases [118][127]
4. **Tool caching:** Cache tool definitions host-side to avoid repeated `tools/list` calls [118]

### Production Readiness
1. Replace `InMemoryVectorStore` with durable backend (Qdrant, PostgreSQL, MongoDB) [137]
2. Add monitoring/logging for tool calls and errors
3. Implement rate limiting and timeout for tool execution
4. Add human-in-the-loop approval for destructive operations

---

## References

[1] https://platform.claude.com/cookbook/skills-notebooks-01-skills-introduction
[4] https://support.claude.com/en/articles/12111783-create-and-edit-files-with-claude
[14] https://www.guvi.in/blog/create-and-edit-files-with-claude/
[32] https://vercel.com/academy/build-ai-agent-harness
[35] https://docs.langchain.com/oss/python/deepagents/sandboxes
[37] https://github.com/vercel-labs/bash-tool
[41] https://www.kunalganglani.com/blog/ai-agent-sandbox-linux-vm
[44] https://ubos.tech/news/just-bash-a-secure-simulated-bash-environment-for-ai-agents/
[87] https://arxiv.org/html/2601.09292
[88] https://arxiv.org/html/2609.26693v1
[96] https://dev.to/plasmon_imp/turuhu-bichu-sidemoda-kiimoderuhasheng-tenakatuta-1p1i
[97] https://www.jdhodges.com/blog/local-llms-on-tool-calling-2026-pt1-local-lm/
[99] https://awesomeagents.ai/tools/best-ai-models-tool-use-2026/
[105] https://next.redhat.com/2025/11/26/tool-rag-the-next-breakthrough-in-scalable-ai-agents/
[110] https://www.mdpi.com/1999-4893/19/6/447
[112] https://tianpan.co/blog/2026/01/30/advanced-tool-use-production-ai-agents
[113] https://www.linkedin.com/posts/agent-ops-alliance_rag-for-agentic-ai-tool-loading-gpt-activity-7436369598427602944-DR1z
[114] https://www.linkedin.com/posts/ravigoel_tool-search-openai-api-activity-7439508825545617408-mYpD
[116] https://www.linkedin.com/posts/ai-agent-builder_aiagents-dataengineering-softwarearchitecture-activity-7487748081032126464-H49R
[118] https://modelcontextprotocol.io/docs/2026-07-28/develop/clients/client-best-practices
[120] https://arxiv.org/html/2602.14878v1
[127] https://www.developersdigest.tech/blog/mcp-roadmap-progressive-discovery-agent-auth
[131] https://docs.rs/rig/latest/rig/tool/trait.ToolEmbedding.html
[133] https://docs.rs/crate/rig-core/latest/source/examples/rag_dynamic_tools.rs
[137] https://rig.rs/docs/concepts/rag/
