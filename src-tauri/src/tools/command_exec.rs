use crate::tools::paths::{home_dir, resolve_user_path};
use crate::tools::safeguards::{truncate_output, validate_command};
use rig::tool::{Tool, ToolContext};
use serde::{Deserialize, Serialize};
use std::{fmt, fs, path::PathBuf};

#[derive(Debug)]
pub struct CommandError(pub String);
impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}
impl std::error::Error for CommandError {}

/// Resolves the working directory: `~`/`$HOME`/relative paths expanded against the user's home
/// (never the app's own directory, which is `src-tauri/` in development), invented `/home/<name>`
/// paths mapped to the real home. Defaults to the home directory.
fn resolve_and_ensure_dir(cwd: Option<&str>) -> PathBuf {
    let target_path = match cwd {
        Some(path) if !path.trim().is_empty() => resolve_user_path(path),
        _ => home_dir(),
    };
    if !target_path.exists() {
        if fs::create_dir_all(&target_path).is_err() {
            return home_dir();
        }
    } else if !target_path.is_dir() {
        return home_dir();
    }
    target_path
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct ExecuteCommandArgs {
    pub command: String,
    pub cwd: Option<String>,
}

pub struct ExecuteCommandTool;

impl ExecuteCommandTool {
    /// Direct entry point used by the deterministic direct-call path: runs the tool without an
    /// agent loop or `ToolContext`. `Tool::call` delegates here, so behaviour is identical.
    pub async fn run(&self, args: ExecuteCommandArgs) -> Result<String, CommandError> {
        // Enforce anti-rogue security safeguards
        if let Err(sec_err) = validate_command(&args.command) {
            return Ok(sec_err);
        }

        let work_dir = resolve_and_ensure_dir(args.cwd.as_deref());

        let sanitized_cmd = if args.command.contains("\\n") && !args.command.contains('\n') {
            args.command.replace("\\r\\n", "\n").replace("\\n", "\n")
        } else {
            args.command.clone()
        };

        let mut cmd = tokio::process::Command::new("bash");
        cmd.arg("-c").arg(&sanitized_cmd);
        cmd.current_dir(&work_dir);
        cmd.kill_on_drop(true);

        let timeout_secs = std::env::var("ATLAS_COMMAND_TIMEOUT_SECS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|v| *v > 0)
            .unwrap_or(300);
        let output =
            match tokio::time::timeout(std::time::Duration::from_secs(timeout_secs), cmd.output())
                .await
            {
                Ok(Ok(out)) => out,
                Ok(Err(e)) => {
                    return Err(CommandError(format!("Failed to execute command: {}", e)))
                }
                Err(_) => {
                    return Err(CommandError(format!(
                        "Command timed out after {} seconds and was terminated.",
                        timeout_secs
                    )))
                }
            };

        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let exit_code = output.status.code().unwrap_or(-1);

        let combined = format!(
            "Exit Code: {}\n--- STDOUT ---\n{}\n--- STDERR ---\n{}",
            exit_code,
            stdout.trim(),
            stderr.trim()
        );

        Ok(truncate_output(&combined, 12000))
    }
}

impl Tool for ExecuteCommandTool {
    const NAME: &'static str = "execute_command";
    type Error = CommandError;
    type Args = ExecuteCommandArgs;
    type Output = String;

    async fn call(
        &self,
        _context: &mut ToolContext,
        args: Self::Args,
    ) -> Result<Self::Output, Self::Error> {
        self.run(args).await
    }

    fn description(&self) -> String {
        "Executes a bash CLI command on Linux. Use for git, cargo, system management, compiling code, and shell scripts.".to_string()
    }

    fn parameters(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "command": {
                    "type": "string",
                    "description": "The exact bash command string to execute."
                },
                "cwd": {
                    "type": "string",
                    "description": "Optional working directory path."
                }
            },
            "required": ["command"]
        })
    }
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct GetHelpArgs {
    pub command: String,
}

pub struct GetCommandHelpTool;

impl Tool for GetCommandHelpTool {
    const NAME: &'static str = "get_command_help";
    type Error = CommandError;
    type Args = GetHelpArgs;
    type Output = String;

    async fn call(
        &self,
        _context: &mut ToolContext,
        args: Self::Args,
    ) -> Result<Self::Output, Self::Error> {
        let requested = args.command.trim();
        if requested.is_empty()
            || requested.chars().any(|c| {
                matches!(
                    c,
                    ';' | '&'
                        | '|'
                        | '>'
                        | '<'
                        | '`'
                        | '$'
                        | '\n'
                        | '\r'
                        | '\\'
                        | '('
                        | ')'
                        | '{'
                        | '}'
                )
            })
        {
            return Err(CommandError(
                "get_command_help accepts only a command/subcommand name, not shell syntax."
                    .to_string(),
            ));
        }
        let mut parts = requested.split_whitespace();
        let binary = parts.next().unwrap_or_default();
        if binary.is_empty() || parts.clone().count() > 5 {
            return Err(CommandError(
                "get_command_help accepts a short command name plus optional subcommands."
                    .to_string(),
            ));
        }
        let output = tokio::process::Command::new(binary)
            .args(parts)
            .arg("--help")
            .kill_on_drop(true)
            .output()
            .await;

        match output {
            Ok(out) => {
                let stdout = String::from_utf8_lossy(&out.stdout);
                let stderr = String::from_utf8_lossy(&out.stderr);
                let res = if !stdout.trim().is_empty() {
                    stdout.to_string()
                } else {
                    stderr.to_string()
                };
                Ok(truncate_output(&res, 12000))
            }
            Err(e) => Err(CommandError(format!("Failed to retrieve help: {}", e))),
        }
    }

    fn description(&self) -> String {
        "Retrieves documentation and usage flags for a CLI tool by executing 'command --help'. Use before executing unfamiliar commands.".to_string()
    }

    fn parameters(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "command": {
                    "type": "string",
                    "description": "The command binary name to look up help for (e.g., 'cargo', 'git commit', 'dnf')."
                }
            },
            "required": ["command"]
        })
    }
}
