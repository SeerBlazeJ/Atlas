use crate::tools::paths::resolve_user_path;
use crate::tools::safeguards::{truncate_output, validate_write_path};
use rig::tool::{Tool, ToolContext};
use serde::{Deserialize, Serialize};
use std::{fmt, fs, path::Path};
use walkdir::WalkDir;

#[derive(Debug)]
pub struct FileOpError(pub String);
impl fmt::Display for FileOpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}
impl std::error::Error for FileOpError {}

// ================= Write File Tool =================

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct WriteFileArgs {
    pub path: String,
    pub content: String,
}

pub struct WriteFileTool;

impl Tool for WriteFileTool {
    const NAME: &'static str = "write_file";
    type Error = FileOpError;
    type Args = WriteFileArgs;
    type Output = String;

    async fn call(
        &self,
        _context: &mut ToolContext,
        args: Self::Args,
    ) -> Result<Self::Output, Self::Error> {
        // Resolve `~`, `$HOME` and relative paths first (they otherwise land in the app's own
        // working directory), then validate the path that will really be written.
        let resolved = resolve_user_path(&args.path);
        let target_path = resolved.as_path();

        if let Some(parent) = target_path.parent() {
            if !parent.as_os_str().is_empty() && !parent.exists() {
                let _ = fs::create_dir_all(parent);
            }
        }

        // Validate the canonical parent so a symlink inside an otherwise-safe directory cannot
        // redirect a write into /etc, /boot, /proc, etc. Lexical normalization alone cannot catch
        // that case.
        let validation_path = if target_path.exists() {
            target_path.canonicalize().unwrap_or_else(|_| target_path.to_path_buf())
        } else if let Some(parent) = target_path.parent() {
            match (parent.canonicalize(), target_path.file_name()) {
                (Ok(parent), Some(name)) => parent.join(name),
                _ => target_path.to_path_buf(),
            }
        } else {
            target_path.to_path_buf()
        };
        if let Err(err) = validate_write_path(&validation_path.to_string_lossy()) {
            return Ok(err);
        }

        let sanitized_content = if args.content.contains("\\n") && !args.content.contains('\n') {
            args.content
                .replace("\\r\\n", "\n")
                .replace("\\n", "\n")
                .replace("\\t", "\t")
        } else {
            args.content.clone()
        };

        match fs::write(target_path, &sanitized_content) {
            Ok(_) => {
                let filename = target_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("file")
                    .to_string();
                let size = sanitized_content.len();
                let ext = target_path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_lowercase();

                let mime = match ext.as_str() {
                    "rs" => "text/x-rust",
                    "py" => "text/x-python",
                    "json" => "application/json",
                    "toml" => "text/x-toml",
                    "md" => "text/markdown",
                    "html" => "text/html",
                    "css" => "text/css",
                    "js" | "jsx" | "ts" | "tsx" => "text/javascript",
                    _ => "text/plain",
                };

                let file_payload = serde_json::json!({
                    "name": filename,
                    "path": target_path.to_string_lossy(),
                    "mime": mime,
                    "size": size
                });

                Ok(format!(
                    "Successfully wrote {} bytes to '{}'\n[FILE_GENERATED]{}[/FILE_GENERATED]",
                    size,
                    target_path.display(),
                    file_payload
                ))
            }
            Err(e) => Err(FileOpError(format!("Failed to write file '{}': {}", target_path.display(), e))),
        }
    }

    fn description(&self) -> String {
        "Creates or updates a plain text, source-code or configuration file on disk. For .docx, .pdf or .pptx use create_document instead.".to_string()
    }

    fn parameters(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Target file path."
                },
                "content": {
                    "type": "string",
                    "description": "Full file content string."
                }
            },
            "required": ["path", "content"]
        })
    }
}

// ================= Read File Tool =================

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct ReadFileArgs {
    pub path: String,
    pub max_lines: Option<usize>,
}

pub struct ReadFileTool;

impl ReadFileTool {
    /// Direct entry point used by the deterministic direct-call path: runs the tool without an
    /// agent loop or `ToolContext`. `Tool::call` delegates here, so behaviour is identical.
    pub async fn run(&self, args: ReadFileArgs) -> Result<String, FileOpError> {
        let resolved = resolve_user_path(&args.path);
        let path = resolved.as_path();
        if !path.exists() {
            return Err(FileOpError(format!("File does not exist: '{}'", path.display())));
        }

        match fs::read_to_string(path) {
            Ok(content) => {
                let limit = args.max_lines.unwrap_or(500);
                let lines: Vec<&str> = content.lines().take(limit).collect();
                let joined = lines.join("\n");
                Ok(truncate_output(&joined, 12000))
            }
            Err(e) => Err(FileOpError(format!("Failed to read file: {}", e))),
        }
    }
}

impl Tool for ReadFileTool {
    const NAME: &'static str = "read_file";
    type Error = FileOpError;
    type Args = ReadFileArgs;
    type Output = String;

    async fn call(
        &self,
        _context: &mut ToolContext,
        args: Self::Args,
    ) -> Result<Self::Output, Self::Error> {
        self.run(args).await
    }

    fn description(&self) -> String {
        "Reads text content from a file on disk.".to_string()
    }

    fn parameters(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path to the file to read."
                },
                "max_lines": {
                    "type": "integer",
                    "description": "Optional maximum number of lines to read (default 500)."
                }
            },
            "required": ["path"]
        })
    }
}

// ================= List Directory Tool =================

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct ListDirArgs {
    pub path: String,
}

pub struct ListDirTool;

impl ListDirTool {
    /// Direct entry point used by the deterministic direct-call path: runs the tool without an
    /// agent loop or `ToolContext`. `Tool::call` delegates here, so behaviour is identical.
    pub async fn run(&self, args: ListDirArgs) -> Result<String, FileOpError> {
        let resolved = resolve_user_path(&args.path);
        let path = resolved.as_path();
        if !path.exists() || !path.is_dir() {
            return Err(FileOpError(format!("Path is not a valid directory: '{}'", path.display())));
        }

        match fs::read_dir(path) {
            Ok(entries) => {
                let mut items = Vec::new();
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().to_string();
                    let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
                    let tag = if is_dir { "[DIR]" } else { "[FILE]" };
                    items.push(format!("{} {}", tag, name));
                }
                items.sort();
                Ok(truncate_output(&items.join("\n"), 12000))
            }
            Err(e) => Err(FileOpError(format!("Failed to list directory: {}", e))),
        }
    }
}

impl Tool for ListDirTool {
    const NAME: &'static str = "list_directory";
    type Error = FileOpError;
    type Args = ListDirArgs;
    type Output = String;

    async fn call(
        &self,
        _context: &mut ToolContext,
        args: Self::Args,
    ) -> Result<Self::Output, Self::Error> {
        self.run(args).await
    }

    fn description(&self) -> String {
        "Lists files and subdirectories within a target folder.".to_string()
    }

    fn parameters(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Directory path to list."
                }
            },
            "required": ["path"]
        })
    }
}

// ================= Find Files Tool =================

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct FindFilesArgs {
    pub root: String,
    pub pattern: String,
}

pub struct FindFilesTool;

impl FindFilesTool {
    /// Direct entry point used by the deterministic direct-call path: runs the tool without an
    /// agent loop or `ToolContext`. `Tool::call` delegates here, so behaviour is identical.
    pub async fn run(&self, args: FindFilesArgs) -> Result<String, FileOpError> {
        let pattern_lower = args.pattern.to_lowercase();
        let mut matches = Vec::new();

        for entry in WalkDir::new(resolve_user_path(&args.root))
            .max_depth(6)
            .into_iter()
            .filter_map(|e| e.ok())
        {
            let path_str = entry.path().to_string_lossy();
            if path_str.to_lowercase().contains(&pattern_lower) {
                matches.push(path_str.to_string());
                if matches.len() >= 100 {
                    break;
                }
            }
        }

        if matches.is_empty() {
            Ok("No matching files found.".to_string())
        } else {
            Ok(truncate_output(&matches.join("\n"), 12000))
        }
    }
}

impl Tool for FindFilesTool {
    const NAME: &'static str = "find_files";
    type Error = FileOpError;
    type Args = FindFilesArgs;
    type Output = String;

    async fn call(
        &self,
        _context: &mut ToolContext,
        args: Self::Args,
    ) -> Result<Self::Output, Self::Error> {
        self.run(args).await
    }

    fn description(&self) -> String {
        "Searches for files matching a keyword pattern starting from a root directory.".to_string()
    }

    fn parameters(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "root": {
                    "type": "string",
                    "description": "Root directory path to search from."
                },
                "pattern": {
                    "type": "string",
                    "description": "Search pattern or string match."
                }
            },
            "required": ["root", "pattern"]
        })
    }
}
