use crate::tools::paths::{home_dir, resolve_user_path};
use crate::tools::safeguards::{truncate_output, validate_command};
use rig::tool::{Tool, ToolContext};
use serde::{Deserialize, Serialize};
use std::{
    fmt, fs,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Debug)]
pub struct PythonError(pub String);
impl fmt::Display for PythonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}
impl std::error::Error for PythonError {}

/// Resolves the working directory with the shared path resolver (`~`, `$HOME`, relative paths and
/// invented `/home/<name>` paths all end up under the real home). Defaults to ~/Documents so
/// generated files are easy to find.
fn resolve_and_ensure_dir(cwd: Option<&str>) -> PathBuf {
    let target_path = match cwd {
        Some(path) if !path.trim().is_empty() => resolve_user_path(path),
        _ => home_dir().join("Documents"),
    };
    if !target_path.exists() {
        let _ = fs::create_dir_all(&target_path);
    }
    if target_path.is_dir() {
        target_path
    } else {
        home_dir()
    }
}

/// Tries to auto-install missing Python document libraries using pip --user.
/// Also attempts dnf install as fallback on Fedora.
fn try_autoinstall_missing_deps(stderr: &str) -> bool {
    if std::env::var("ATLAS_AUTO_INSTALL_PYTHON_DEPS").ok().as_deref() != Some("1") {
        return false;
    }
    if !stderr.contains("ModuleNotFoundError") && !stderr.contains("No module named") {
        return false;
    }

    // Attempt pip install --user (works offline if packages already cached)
    let pip_args = [
        "-m", "pip", "install", "--user", "--quiet",
        "python-docx", "reportlab", "python-pptx", "matplotlib", "fpdf2", "pandas", "openpyxl",
    ];
    let first_ok = Command::new("python3")
        .args(pip_args)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);

    // Also try pip3 in case python3 -m pip is not configured.
    let second_ok = if first_ok {
        false
    } else {
        Command::new("pip3")
            .args(["install", "--user", "--quiet", "python-docx", "reportlab", "python-pptx"])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    };

    first_ok || second_ok
}

/// Sanitizes and normalizes Python script input.
/// Handles double-escaped JSON string arguments (e.g. `\n` sequence instead of actual newlines)
/// which causes `SyntaxError: unexpected character after line continuation character`.
pub fn sanitize_python_code(code: &str) -> String {
    let has_literal_newlines = code.contains("\\n") || code.contains("\\r\\n");
    if !has_literal_newlines {
        return code.to_string();
    }

    let actual_newlines = code.matches('\n').count();
    let literal_newlines = code.matches("\\n").count() + code.matches("\\r\\n").count();

    // Only rewrite when the entire script is effectively a JSON-escaped one-liner. Do not
    // rewrite literal \n sequences inside otherwise valid Python strings.
    if actual_newlines < 2 && literal_newlines >= 2 {
        return code
            .replace("\\r\\n", "\n")
            .replace("\\n", "\n")
            .replace("\\t", "\t");
    }

    code.to_string()
}

/// Writes Python code to a temp file and executes it.
/// Using a temp file avoids shell argument length limits and quote-escaping issues
/// that arise when passing complex scripts via `python3 -c "..."`.
fn run_via_tempfile(code: &str, work_dir: &Path) -> std::io::Result<std::process::Output> {
    let sanitized = sanitize_python_code(code);

    // Write code to a temp .py file in the working directory
    let tmp_path = work_dir.join(format!(
        "_atlas_exec_{}_{}.py",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
    ));
    fs::write(&tmp_path, &sanitized)?;

    let mut output = Command::new("python3")
        .arg(&tmp_path)
        .current_dir(work_dir)
        .output()?;

    // If python failed with SyntaxError related to line continuation or invalid control chars,
    // attempt a fallback retry by replacing all literal `\n` sequences directly.
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if stderr.contains("unexpected character after line continuation character") {
            let fallback_code = code
                .replace("\\r\\n", "\n")
                .replace("\\n", "\n")
                .replace("\\t", "\t");
            if fallback_code != sanitized {
                let _ = fs::write(&tmp_path, &fallback_code);
                if let Ok(retry_output) = Command::new("python3")
                    .arg(&tmp_path)
                    .current_dir(work_dir)
                    .output()
                {
                    output = retry_output;
                }
            }
        }
    }

    // Always clean up the temp file
    let _ = fs::remove_file(&tmp_path);

    Ok(output)
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct ExecutePythonArgs {
    pub code: String,
    pub cwd: Option<String>,
}

pub struct ExecutePythonTool;

impl ExecutePythonTool {
    /// Direct entry point used by the deterministic direct-call path: runs the tool without an
    /// agent loop or `ToolContext`. `Tool::call` delegates here, so behaviour is identical.
    pub async fn run(&self, args: ExecutePythonArgs) -> Result<String, PythonError> {
        // Enforce safeguards on python script input
        if let Err(sec_err) = validate_command(&args.code) {
            return Ok(sec_err);
        }

        let work_dir = resolve_and_ensure_dir(args.cwd.as_deref());

        let run_script = |dir: &Path| -> std::io::Result<std::process::Output> {
            run_via_tempfile(&args.code, dir)
        };

        let mut output = run_script(&work_dir)
            .map_err(|e| PythonError(format!("Failed to execute python3: {}", e)))?;
        let mut stderr = String::from_utf8_lossy(&output.stderr).to_string();

        // Retry once with auto-installed deps if ModuleNotFoundError
        if try_autoinstall_missing_deps(&stderr) {
            if let Ok(retry_output) = run_script(&work_dir) {
                output = retry_output;
                stderr = String::from_utf8_lossy(&output.stderr).to_string();
            }
        }

        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let exit_code = output.status.code().unwrap_or(-1);

        // Collect file paths from multiple sources
        let mut created_paths: Vec<String> = Vec::new();

        // 1. Scan stdout lines for common file-created messages
        for line in stdout.lines() {
            let t = line.trim();
            // Patterns: "Created /path/file.docx", "Saved to: /path/file.pdf", plain paths
            if t.ends_with(".docx")
                || t.ends_with(".pdf")
                || t.ends_with(".pptx")
                || t.ends_with(".png")
                || t.ends_with(".csv")
                || t.ends_with(".xlsx")
            {
                // Strip common prefixes
                let candidate = t
                    .trim_start_matches("Successfully created: ")
                    .trim_start_matches("Created: ")
                    .trim_start_matches("Created ")
                    .trim_start_matches("Saved to: ")
                    .trim_start_matches("Saved: ")
                    .trim_matches(&['\'', '"', ' '][..]);
                created_paths.push(candidate.to_string());
            }
        }

        // Do not scan Python source text for file names. A script can legitimately mention an
        // existing path without creating it, which caused stale/false FILE_GENERATED cards.

        // Build file metadata markers for each existing generated file
        let mut file_markers = String::new();
        let mut seen_paths: Vec<String> = Vec::new();

        for candidate in &created_paths {
            if exit_code != 0 {
                continue;
            }
            let path_obj = Path::new(candidate);
            let full_path = if path_obj.is_absolute() {
                path_obj.to_path_buf()
            } else {
                work_dir.join(path_obj)
            };

            let full_path_str = full_path.to_string_lossy().to_string();
            if seen_paths.contains(&full_path_str) {
                continue;
            }

            if full_path.exists() {
                seen_paths.push(full_path_str.clone());

                let filename = full_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("document")
                    .to_string();
                let metadata = fs::metadata(&full_path).ok();
                let size = metadata.map(|m| m.len()).unwrap_or(0);
                let ext = full_path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_lowercase();

                let mime = match ext.as_str() {
                    "pdf" => "application/pdf",
                    "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
                    "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
                    "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                    "png" => "image/png",
                    "csv" => "text/csv",
                    _ => "application/octet-stream",
                };

                let file_payload = serde_json::json!({
                    "name": filename,
                    "path": full_path_str,
                    "mime": mime,
                    "size": size
                });

                file_markers.push_str(&format!("\n[FILE_GENERATED]{}[/FILE_GENERATED]\n", file_payload));
            }
        }

        // A successful script that did not print a recognized path still gets a normal working-dir
        // note; the model is explicitly instructed to print generated file paths.
        let working_dir_note = if exit_code == 0 && file_markers.is_empty() {
            format!("\n[Working directory: {}]", work_dir.display())
        } else {
            String::new()
        };

        let combined = format!(
            "Exit Code: {}\nWorking Dir: {}\n--- STDOUT ---\n{}\n--- STDERR ---\n{}{}{}",
            exit_code,
            work_dir.display(),
            stdout.trim(),
            stderr.trim(),
            file_markers,
            working_dir_note,
        );

        Ok(truncate_output(&combined, 12000))
    }
}

impl Tool for ExecutePythonTool {
    const NAME: &'static str = "execute_python";
    type Error = PythonError;
    type Args = ExecutePythonArgs;
    type Output = String;

    async fn call(
        &self,
        _context: &mut ToolContext,
        args: Self::Args,
    ) -> Result<Self::Output, Self::Error> {
        self.run(args).await
    }

    fn description(&self) -> String {
        "Executes Python 3 scripts. Use for custom code, analysis, charts and rich layouts not covered by create_document. Save user-facing files to ~/Documents/ by default. Always print the full saved file path at the end of the script using print().".to_string()
    }

    fn parameters(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "code": {
                    "type": "string",
                    "description": "Complete Python 3 script. Always end with print() of the saved file path."
                },
                "cwd": {
                    "type": "string",
                    "description": "Optional working directory. Defaults to ~/Documents/."
                }
            },
            "required": ["code"]
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_python_code_single_line_escaped() {
        let input = "from docx import Document\\nimport os\\n\\ndoc = Document()\\nprint('ok')";
        let sanitized = sanitize_python_code(input);
        assert!(!sanitized.contains("\\n"));
        assert_eq!(sanitized.lines().count(), 5);
    }

    #[test]
    fn test_sanitize_python_code_already_multiline() {
        let input = "import os\nimport sys\nprint('hello')";
        let sanitized = sanitize_python_code(input);
        assert_eq!(sanitized, input);
    }
}
