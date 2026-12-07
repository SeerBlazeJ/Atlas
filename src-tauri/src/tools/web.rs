use rig::tool::{Tool, ToolContext};
use serde::{Deserialize, Serialize};
use std::{env, fmt, path::PathBuf};

#[derive(Debug)]
pub struct StringError(pub String);
impl fmt::Display for StringError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for StringError {}

fn default_max_results() -> u8 { 3 }

fn normalized_max_results(value: u8) -> u8 {
    if value == 0 { 3 } else { value.clamp(1, 10) }
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct WebSearchArgs {
    pub query: String,
    #[serde(default = "default_max_results")]
    pub max_results: u8,
}

#[derive(Deserialize, Debug)]
pub struct ScrapeResult {
    pub title: Option<String>,
    pub url: Option<String>,
    pub content: Option<String>,
    pub error: Option<String>,
}

pub struct WebSearchTool;

impl WebSearchTool {
    /// Direct entry point used by the deterministic direct-call path: runs the tool without an
    /// agent loop or `ToolContext`. `Tool::call` delegates here, so behaviour is identical.
    pub async fn run(&self, args: WebSearchArgs) -> Result<String, StringError> {
        let query = args.query.trim();
        if query.is_empty() {
            return Err(StringError("web search query must not be empty".to_string()));
        }
        // Keep local-model tool calls bounded even if the model asks for an excessive number.
        let max_results = normalized_max_results(args.max_results);

        let jar_path = scraper_jar_path()
            .ok_or_else(|| StringError("Java web scraper JAR was not found. Set ATLAS_SCRAPER_JAR or package the built scraper JAR with Atlas.".to_string()))?;

        let output = tokio::process::Command::new("java")
            .arg("-jar")
            .arg(&jar_path)
            .arg(query)
            .arg(max_results.to_string())
            .kill_on_drop(true)
            .output()
            .await
            .map_err(|e| StringError(format!("Failed to execute Java process: {}", e)))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(StringError(format!("Java scraper failed: {}", stderr)));
        }

        let json_output = String::from_utf8_lossy(&output.stdout);

        let results: Vec<ScrapeResult> = serde_json::from_str(&json_output)
            .map_err(|e| StringError(format!("Failed to parse JSON: {}", e)))?;

        // Format the results into a clean Markdown string for the LLM to read
        let mut final_context = String::new();
        for (i, res) in results.iter().enumerate() {
            if let Some(err) = &res.error {
                final_context.push_str(&format!("### Source {}: Error\n{}\n\n", i + 1, err));
                continue;
            }

            let title = res.title.as_deref().unwrap_or("Untitled");
            let url = res.url.as_deref().unwrap_or("No URL");
            let content = res.content.as_deref().unwrap_or("No content extracted.");

            final_context.push_str(&format!(
                "### Source {}: {}\n**URL:** {}\n**Content:**\n{}\n\n---\n\n",
                i + 1,
                title,
                url,
                content
            ));
        }

        if final_context.is_empty() {
            Ok("No relevant search results found.".to_string())
        } else {
            Ok(final_context)
        }
    }
}


fn scraper_jar_path() -> Option<PathBuf> {
    const JAR_NAME: &str = "scraper-1.0-SNAPSHOT-jar-with-dependencies.jar";
    let mut candidates = Vec::new();
    if let Ok(p) = env::var("ATLAS_SCRAPER_JAR") {
        candidates.push(PathBuf::from(p));
    }
    if let Ok(manifest) = env::var("CARGO_MANIFEST_DIR") {
        candidates.push(PathBuf::from(&manifest).join("java-scraper/target").join(JAR_NAME));
        candidates.push(PathBuf::from(&manifest).join("resources").join(JAR_NAME));
    }
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join(JAR_NAME));
            candidates.push(dir.join("resources").join(JAR_NAME));
        }
    }
    candidates.push(PathBuf::from("java-scraper/target").join(JAR_NAME));
    candidates.push(PathBuf::from("src-tauri/java-scraper/target").join(JAR_NAME));
    candidates.into_iter().find(|p| p.is_file())
}

impl Tool for WebSearchTool {
    const NAME: &'static str = "web_search";

    type Error = StringError;
    type Args = WebSearchArgs;
    type Output = String;

    async fn call(
        &self,
        _context: &mut ToolContext,
        args: Self::Args,
    ) -> Result<Self::Output, Self::Error> {
        self.run(args).await
    }

    fn description(&self) -> String {
        "Searches the web for real-time information. Use this when you need current facts, news, or specific research that goes beyond your training data. Returns structured Markdown summaries of the top search results.".to_string()
    }

    fn parameters(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "The search phrase to look up on the web."
                },
                "max_results": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": 10,
                    "default": 3,
                    "description": "Optional number of top articles to read; defaults to 3."
                }
            },
            "required": ["query"]
        })
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_search_defaults_optional_result_count() {
        let args: WebSearchArgs = serde_json::from_value(serde_json::json!({
            "query": "G20 leaders declaration"
        })).unwrap();
        assert_eq!(args.max_results, 3);
    }

    #[test]
    fn web_search_result_count_is_bounded() {
        assert_eq!(normalized_max_results(0), 3);
        assert_eq!(normalized_max_results(1), 1);
        assert_eq!(normalized_max_results(10), 10);
        assert_eq!(normalized_max_results(25), 10);
    }
}
