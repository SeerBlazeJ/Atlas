//! The routing model's fast path: one tool call, no LLM.
//!
//! A routing model can only *choose* (a tool, a catalogued value). It cannot write a shell
//! command or a search query. So arguments come from three places, in this order:
//!   1. literals the user typed (paths, `backticked commands`, quoted names, file extensions),
//!   2. catalogues the router picks from (system facts, well-known folders),
//!   3. otherwise the slot is unresolved and the request escalates to the SLM agent.
//!
//! Safety: the direct path is read-only by construction (plus `remember_information`, which the
//! user explicitly asks for). Anything that writes, deletes, installs or reconfigures goes to
//! the agent.

use crate::database::document_memory::build_vector_store;
use crate::tools::command_exec::{ExecuteCommandArgs, ExecuteCommandTool};
use crate::tools::file_ops::{
    FindFilesArgs, FindFilesTool, ListDirArgs, ListDirTool, ReadFileArgs, ReadFileTool,
};
use crate::tools::firewall::{FirewallArgs, FirewallTool};
use crate::tools::remember::{RememberArgs, RememberTool};
use serde_json::{json, Value};
use std::path::Path;
use surrealdb::{engine::local::Db, Surreal};

/// Longest tool output shown inside the assistant's reply (the live tool card has the rest).
const ANSWER_MAX_CHARS: usize = 6000;

#[derive(Debug, Clone, PartialEq)]
pub enum DirectCall {
    Command { command: String },
    ListDir { path: String },
    ReadFile { path: String },
    FindFiles { root: String, pattern: String },
    FirewallStatus,
    Remember { fact: String },
}

impl DirectCall {
    /// Name shown in the UI's tool card (matches the agent path's tool names).
    pub fn tool_name(&self) -> &'static str {
        match self {
            DirectCall::Command { .. } => "execute_command",
            DirectCall::ListDir { .. } => "list_directory",
            DirectCall::ReadFile { .. } => "read_file",
            DirectCall::FindFiles { .. } => "find_files",
            DirectCall::FirewallStatus => "firewall_manager",
            DirectCall::Remember { .. } => "remember_information",
        }
    }

    pub fn args_json(&self) -> Value {
        match self {
            DirectCall::Command { command } => json!({ "command": command }),
            DirectCall::ListDir { path } => json!({ "path": path }),
            DirectCall::ReadFile { path } => json!({ "path": path }),
            DirectCall::FindFiles { root, pattern } => json!({ "root": root, "pattern": pattern }),
            DirectCall::FirewallStatus => json!({ "action": "status" }),
            DirectCall::Remember { fact } => json!({ "fact": fact }),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Slot filling
// ---------------------------------------------------------------------------------------------

/// Turn the router's labels plus the user's message into a fully specified tool call.
/// `probe` / `directory` are `"other"` when the router was not confident enough.
/// `Err(reason)` means "cannot fill every slot safely": the caller escalates to the SLM agent.
pub fn resolve(
    action: &str,
    probe: &str,
    directory: &str,
    message: &str,
) -> Result<DirectCall, String> {
    match action {
        "list_directory" => {
            let path = explicit_path(message)
                .or_else(|| known_dir(directory))
                .ok_or("no folder could be identified")?;
            require_dir(path).map(|path| DirectCall::ListDir { path })
        }
        "read_file" => {
            let path = explicit_path(message)
                .or_else(|| locate_named_file(message))
                .ok_or("no unambiguous file could be identified")?;
            if Path::new(&path).is_file() {
                Ok(DirectCall::ReadFile { path })
            } else {
                Err(format!("`{path}` is not an existing file"))
            }
        }
        "find_files" => {
            let pattern = extract_pattern(message).ok_or("no search pattern could be identified")?;
            let root = explicit_path(message)
                .or_else(|| known_dir(directory))
                .or_else(home_dir)
                .ok_or("no folder to search in")?;
            require_dir(root).map(|root| DirectCall::FindFiles { root, pattern })
        }
        "system_info" => probe_command(probe)
            .map(|command| DirectCall::Command {
                command: command.to_string(),
            })
            .ok_or_else(|| "that system fact is not in the catalogue".to_string()),
        "firewall_status" => Ok(DirectCall::FirewallStatus),
        "run_command" => {
            let command = extract_backticked(message).ok_or("no exact command was given")?;
            if is_readonly_command(&command) {
                Ok(DirectCall::Command { command })
            } else {
                Err(format!("`{command}` is not on the read-only allowlist"))
            }
        }
        "remember" => {
            let fact = extract_fact(message);
            if fact.is_empty() {
                Err("nothing to remember".to_string())
            } else {
                Ok(DirectCall::Remember { fact })
            }
        }
        other => Err(format!("`{other}` has no direct implementation")),
    }
}

/// Fixed, read-only commands for the router's `system_info` catalogue.
pub fn probe_command(label: &str) -> Option<&'static str> {
    Some(match label {
        "disk_usage" => "df -h -x tmpfs -x devtmpfs",
        "memory_usage" => "free -h",
        "cpu_info" => "lscpu | head -n 20",
        "uptime" => "uptime",
        "ip_addresses" => "ip -brief address",
        "kernel_version" => "uname -srmo",
        "top_processes" => "ps aux --sort=-%mem | head -n 11",
        "listening_ports" => "ss -tuln",
        "date_time" => "date",
        "current_user" => "whoami",
        "hostname" => "hostname",
        _ => return None,
    })
}

const READONLY_COMMANDS: &[&str] = &[
    "ls", "cat", "head", "tail", "pwd", "df", "du", "free", "uptime", "uname", "whoami",
    "hostname", "date", "lscpu", "lsblk", "wc", "grep", "stat", "file", "id", "which", "echo",
    "ps", "ss",
];

const FORBIDDEN_CHARS: &[char] = &[';', '&', '>', '<', '`', '$', '\n', '\r', '\\', '(', ')', '{', '}'];

/// True only for simple pipelines of harmless read-only programs: no redirection, chaining,
/// substitution or subshells, and nothing that follows output forever.
pub fn is_readonly_command(command: &str) -> bool {
    let command = command.trim();
    if command.is_empty() || command.chars().any(|c| FORBIDDEN_CHARS.contains(&c)) {
        return false;
    }
    command.split('|').all(|segment| {
        let mut words = segment.split_whitespace();
        let first = match words.next() {
            Some(first) => first,
            None => return false,
        };
        if words.any(|w| matches!(w, "-f" | "-F" | "--follow")) {
            return false;
        }
        READONLY_COMMANDS.contains(&first)
    })
}

fn home_dir() -> Option<String> {
    std::env::var("HOME")
        .ok()
        .or_else(|| std::env::var("USERPROFILE").ok())
        .filter(|h| !h.is_empty())
}

fn expand_tilde(path: &str) -> String {
    if path == "~" {
        return home_dir().unwrap_or_else(|| path.to_string());
    }
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(home) = home_dir() {
            return format!("{}/{}", home.trim_end_matches('/'), rest);
        }
    }
    path.to_string()
}

fn known_dir(label: &str) -> Option<String> {
    let home = home_dir()?;
    let sub = match label {
        "home" => return Some(home),
        "documents" => "Documents",
        "downloads" => "Downloads",
        "desktop" => "Desktop",
        "pictures" => "Pictures",
        "music" => "Music",
        "videos" => "Videos",
        _ => return None,
    };
    Some(format!("{}/{}", home.trim_end_matches('/'), sub))
}

fn require_dir(path: String) -> Result<String, String> {
    if Path::new(&path).is_dir() {
        Ok(path)
    } else {
        Err(format!("`{path}` is not an existing directory"))
    }
}

fn trim_token(token: &str) -> &str {
    token
        .trim_matches(|c: char| {
            matches!(
                c,
                '"' | '\'' | '`' | '(' | ')' | '[' | ']' | '<' | '>' | ',' | ';' | ':' | '!' | '?'
            )
        })
        .trim_end_matches('.')
}

/// First absolute (`/x`) or home-relative (`~/x`) path in the message. Double-quoted and
/// backticked paths may contain spaces.
pub fn explicit_path(message: &str) -> Option<String> {
    for (i, segment) in message.split(|c: char| c == '"' || c == '`').enumerate() {
        if i % 2 == 1 {
            let s = segment.trim();
            if s.starts_with('/') || s.starts_with("~/") || s == "~" {
                return Some(expand_tilde(s));
            }
        }
    }
    for token in message.split_whitespace() {
        let t = trim_token(token);
        let is_path = (t.len() > 1 && (t.starts_with('/') || t.starts_with("~/"))) || t == "~";
        if is_path {
            return Some(expand_tilde(t));
        }
    }
    None
}

fn looks_like_filename(token: &str) -> bool {
    if token.contains('/') {
        return false;
    }
    match token.rsplit_once('.') {
        Some((stem, ext)) => {
            !stem.is_empty()
                && (1..=5).contains(&ext.len())
                && ext.chars().all(|c| c.is_ascii_alphanumeric())
        }
        None => false,
    }
}

/// A bare file name ("notes.txt") is looked up in the usual places; it must match exactly one
/// file, otherwise we do not guess.
fn locate_named_file(message: &str) -> Option<String> {
    let home = home_dir()?;
    let home = home.trim_end_matches('/').to_string();
    let dirs = [
        format!("{home}/Documents"),
        format!("{home}/Downloads"),
        format!("{home}/Desktop"),
        home,
    ];
    for token in message.split_whitespace() {
        let t = trim_token(token);
        if !looks_like_filename(t) {
            continue;
        }
        let mut found: Vec<String> = dirs
            .iter()
            .map(|d| Path::new(d).join(t))
            .filter(|p| p.is_file())
            .map(|p| p.to_string_lossy().to_string())
            .collect();
        if !found.is_empty() {
            return if found.len() == 1 { found.pop() } else { None };
        }
    }
    None
}

const KNOWN_EXTENSIONS: &[&str] = &[
    "pdf", "docx", "doc", "pptx", "xlsx", "csv", "txt", "md", "png", "jpg", "jpeg", "gif", "mp3",
    "mp4", "py", "rs", "json", "zip", "tar", "gz", "sh", "odt", "svg", "epub", "iso", "deb", "rpm",
    "log",
];

fn is_ext(s: &str) -> bool {
    (1..=5).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric())
}

/// Substring that `find_files` should look for (that tool does a case-insensitive substring
/// match on the whole path, not a glob).
pub fn extract_pattern(message: &str) -> Option<String> {
    // 1. "quoted" or `backticked`
    for (i, segment) in message.split(|c: char| c == '"' || c == '`').enumerate() {
        if i % 2 == 1 {
            let s = segment.trim();
            if !s.is_empty() && !s.starts_with('/') && !s.starts_with('~') {
                return Some(s.to_string());
            }
        }
    }
    let tokens: Vec<&str> = message.split_whitespace().map(trim_token).collect();
    // 2. *.ext   3. .ext
    for t in &tokens {
        if let Some(ext) = t.strip_prefix("*.") {
            if is_ext(ext) {
                return Some(format!(".{}", ext.to_lowercase()));
            }
        }
    }
    for t in &tokens {
        if let Some(ext) = t.strip_prefix('.') {
            if is_ext(ext) {
                return Some(format!(".{}", ext.to_lowercase()));
            }
        }
    }
    // 4. a file name such as invoice.pdf
    for t in &tokens {
        if looks_like_filename(t) {
            return Some(t.to_string());
        }
    }
    // 5. "pdf files", "pdfs", "python .py"...
    for t in &tokens {
        let lower = t.to_lowercase();
        let singular = lower.trim_end_matches('s');
        if KNOWN_EXTENSIONS.contains(&lower.as_str()) {
            return Some(format!(".{lower}"));
        }
        if KNOWN_EXTENSIONS.contains(&singular) {
            return Some(format!(".{singular}"));
        }
    }
    // 6. "named X" / "called X"
    for pair in tokens.windows(2) {
        let key = pair[0].to_lowercase();
        if (key == "named" || key == "called") && !pair[1].is_empty() {
            return Some(pair[1].to_string());
        }
    }
    None
}

/// The first `backticked` span, if it is a single line.
pub fn extract_backticked(message: &str) -> Option<String> {
    message
        .split('`')
        .enumerate()
        .find(|&(i, s)| i % 2 == 1 && !s.trim().is_empty())
        .map(|(_, s)| s.trim().to_string())
        .filter(|c| !c.contains('\n'))
}

fn strip_prefixes<'a>(text: &'a str, prefixes: &[&str]) -> &'a str {
    let mut current = text.trim();
    loop {
        let mut changed = false;
        for prefix in prefixes {
            if let Some(head) = current.get(..prefix.len()) {
                if head.eq_ignore_ascii_case(prefix) {
                    current = current[prefix.len()..].trim_start();
                    changed = true;
                    break;
                }
            }
        }
        if !changed {
            return current;
        }
    }
}

const SEARCH_PREFIXES: &[&str] = &[
    "please ",
    "hey atlas, ",
    "atlas, ",
    "atlas ",
    "can you ",
    "could you ",
    "would you ",
    "search the web for ",
    "search the internet for ",
    "search online for ",
    "search for ",
    "look up ",
    "look online for ",
    "google ",
    "find out ",
    "find information about ",
    "find info on ",
];

/// The user's own words, minus the request boilerplate, as the search query.
pub fn extract_search_query(message: &str) -> String {
    let stripped = strip_prefixes(message, SEARCH_PREFIXES);
    let stripped = stripped.trim().trim_end_matches('?').trim();
    let stripped = if stripped.is_empty() { message.trim() } else { stripped };
    stripped.chars().take(200).collect()
}

/// Generic softeners: on their own they say nothing about intent (e.g. "please turn off the
/// firewall" is not a memory request), so they must not be used to *detect* a remember request —
/// only to clean the fact text once a remember intent has already been established some other way.
const REMEMBER_SOFTENERS: &[&str] = &["please ", "atlas, ", "atlas "];

/// Phrases that, once softeners are stripped, unambiguously signal "store this fact".
const REMEMBER_TRIGGERS: &[&str] = &[
    "remember that ",
    "remember: ",
    "remember ",
    "note that ",
    "make a note that ",
    "make a note of ",
    "don't forget that ",
    "don't forget ",
    "keep in mind that ",
    "keep in mind ",
];

/// "remember when we ..." is a question about the past, not a fact to store.
const REMEMBER_QUESTION_LEADS: &[&str] = &[
    "remember when ",
    "remember how ",
    "remember what ",
    "remember why ",
    "remember where ",
    "remember who ",
    "remember if ",
    "remember whether ",
];

const REMEMBER_PREFIXES: &[&str] = &[
    "please ",
    "atlas, ",
    "atlas ",
    "remember that ",
    "remember: ",
    "remember ",
    "note that ",
    "make a note that ",
    "make a note of ",
    "don't forget that ",
    "don't forget ",
    "keep in mind that ",
    "keep in mind ",
];

/// The fact to store, without the "remember that" lead-in.
pub fn extract_fact(message: &str) -> String {
    let stripped = strip_prefixes(message, REMEMBER_PREFIXES);
    let fact = if stripped.is_empty() { message.trim() } else { stripped };
    fact.to_string()
}

/// Keyword backstop, mirroring `pipeline::looks_like_document_project`: when the routing model
/// is unavailable or unsure, an explicit "remember ..." / "don't forget ..." lead-in is
/// unmistakable intent, and letting it fall through to an unsure SLM agent is how facts like
/// "remember that Rex is my dog" went unsaved — the SLM simply didn't call the tool that turn.
///
/// Only a real trigger phrase (`REMEMBER_TRIGGERS`) counts as intent; a bare softener like
/// "please ..." must NOT be treated as a remember request on its own.
/// Conservative lexical backstop for requests that change the host. Used only when the
/// routing model is unavailable/uncertain, so document creation cannot accidentally swallow a
/// second destructive action in the same request.
pub fn looks_like_mutation_request(message: &str) -> bool {
    let m = message.to_ascii_lowercase();
    const MUTATION_PHRASES: &[&str] = &[
        "delete ", "remove ", "erase ", "wipe ", "destroy ", "uninstall ", "install ",
        "upgrade ", "downgrade ", "enable ", "disable ", "turn on ", "turn off ",
        "start ", "stop ", "restart ", "kill ", "terminate ", "create a user",
        "change the firewall", "allow port", "deny port", "ban ip", "unban ip",
        "write to /", "edit /etc", "modify /etc", "change /etc", "overwrite ",
    ];
    MUTATION_PHRASES.iter().any(|p| m.contains(p))
}

pub fn looks_like_remember_request(message: &str) -> Option<String> {
    // Phone keyboards type curly apostrophes ("don’t forget").
    let normalized = message.trim().replace(['\u{2019}', '\u{2018}'], "'");
    // A question asks the assistant something; it does not state a fact to store.
    if normalized.ends_with('?') {
        return None;
    }
    let after_softeners = strip_prefixes(&normalized, REMEMBER_SOFTENERS);
    // Compare via a lowercased copy rather than byte-slicing `after_softeners`, which could
    // panic if a prefix length landed mid multi-byte character.
    let lower = after_softeners.to_ascii_lowercase();
    if REMEMBER_QUESTION_LEADS.iter().any(|p| lower.starts_with(p)) {
        return None;
    }
    if !REMEMBER_TRIGGERS.iter().any(|p| lower.starts_with(p)) {
        return None;
    }
    let fact = strip_prefixes(after_softeners, REMEMBER_PREFIXES).trim();
    if fact.is_empty() {
        None
    } else {
        Some(fact.to_string())
    }
}

// ---------------------------------------------------------------------------------------------
// Execution and presentation
// ---------------------------------------------------------------------------------------------

/// Run the call and return the tool's raw output (or its error text).
pub async fn execute(
    call: &DirectCall,
    db: &Surreal<Db>,
    conversation_id: Option<&str>,
) -> Result<String, String> {
    match call {
        DirectCall::Command { command } => ExecuteCommandTool
            .run(ExecuteCommandArgs {
                command: command.clone(),
                cwd: None,
            })
            .await
            .map_err(|e| e.to_string()),
        DirectCall::ListDir { path } => ListDirTool
            .run(ListDirArgs { path: path.clone() })
            .await
            .map_err(|e| e.to_string()),
        DirectCall::ReadFile { path } => ReadFileTool
            .run(ReadFileArgs {
                path: path.clone(),
                max_lines: Some(200),
            })
            .await
            .map_err(|e| e.to_string()),
        DirectCall::FindFiles { root, pattern } => FindFilesTool
            .run(FindFilesArgs {
                root: root.clone(),
                pattern: pattern.clone(),
            })
            .await
            .map_err(|e| e.to_string()),
        DirectCall::FirewallStatus => FirewallTool
            .run(FirewallArgs {
                action: "status".to_string(),
                port: None,
                ip: None,
                rate: None,
            })
            .await
            .map_err(|e| e.to_string()),
        DirectCall::Remember { fact } => {
            let vector_store =
                build_vector_store(db).map_err(|e| format!("memory store unavailable: {e}"))?;
            RememberTool {
                vector_store,
                conversation_id: conversation_id.map(|s| s.to_string()),
            }
            .run(RememberArgs {
                fact: fact.clone(),
                category: None,
            })
            .await
            .map_err(|e| e.to_string())
        }
    }
}

pub struct Presented {
    /// Markdown shown (and stored) as the assistant's reply.
    pub answer: String,
    /// Short line for text-to-speech; never the raw output.
    pub spoken: String,
}

fn clip(body: &str) -> String {
    let total = body.chars().count();
    if total <= ANSWER_MAX_CHARS {
        return body.to_string();
    }
    let head: String = body.chars().take(ANSWER_MAX_CHARS).collect();
    format!("{head}\n… [first {ANSWER_MAX_CHARS} of {total} characters shown]")
}

/// Fenced block that cannot be broken by backticks inside the content.
fn code_block(body: &str, lang: &str) -> String {
    let body = if body.trim().is_empty() { "(no output)" } else { body.trim_end() };
    let mut fence = "```".to_string();
    while body.contains(&fence) {
        fence.push('`');
    }
    format!("{fence}{lang}\n{body}\n{fence}")
}

pub fn present(call: &DirectCall, output: &str) -> Presented {
    let body = clip(output);
    let (answer, spoken) = match call {
        DirectCall::Command { command } => (
            format!("Here is the output of `{command}`, sir:\n\n{}", code_block(&body, "text")),
            "Here is the output, sir.",
        ),
        DirectCall::ListDir { path } => (
            format!("Contents of `{path}`, sir:\n\n{}", code_block(&body, "text")),
            "Here are the contents, sir.",
        ),
        DirectCall::ReadFile { path } => (
            format!("Contents of `{path}`, sir:\n\n{}", code_block(&body, "text")),
            "Here is the file, sir.",
        ),
        DirectCall::FindFiles { root, pattern } => (
            format!(
                "Files matching `{pattern}` under `{root}`, sir:\n\n{}",
                code_block(&body, "text")
            ),
            "Here is what I found, sir.",
        ),
        DirectCall::FirewallStatus => (
            format!("Current firewall status, sir:\n\n{}", code_block(&body, "json")),
            "Here is the firewall status, sir.",
        ),
        DirectCall::Remember { fact } => (
            format!("Noted, sir. I have stored that in long-term memory: \"{fact}\""),
            "Noted, sir.",
        ),
    };
    Presented {
        answer,
        spoken: spoken.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readonly_allowlist() {
        assert!(is_readonly_command("df -h"));
        assert!(is_readonly_command("ps aux --sort=-%mem | head -n 5"));
        assert!(is_readonly_command("ls -la /tmp | grep log"));
        assert!(!is_readonly_command("rm -rf /tmp/x"));
        assert!(!is_readonly_command("ls; rm x"));
        assert!(!is_readonly_command("cat a > b"));
        assert!(!is_readonly_command("echo $(whoami)"));
        assert!(!is_readonly_command("tail -f /var/log/syslog"));
        assert!(!is_readonly_command("/bin/rm x"));
        assert!(!is_readonly_command("ls | rm"));
        assert!(!is_readonly_command(""));
    }

    #[test]
    fn finds_explicit_paths() {
        assert_eq!(explicit_path("list /tmp please"), Some("/tmp".to_string()));
        assert_eq!(explicit_path("what is in \"/var/log/my dir\"?"), Some("/var/log/my dir".to_string()));
        assert_eq!(explicit_path("read /etc/hostname."), Some("/etc/hostname".to_string()));
        assert_eq!(explicit_path("hello there"), None);
        assert_eq!(explicit_path("and/or maybe"), None);
    }

    #[test]
    fn extracts_patterns() {
        assert_eq!(extract_pattern("find all *.PDF files"), Some(".pdf".to_string()));
        assert_eq!(extract_pattern("find \"budget 2025\" in documents"), Some("budget 2025".to_string()));
        assert_eq!(extract_pattern("find my pdfs"), Some(".pdf".to_string()));
        assert_eq!(extract_pattern("find invoice.docx"), Some("invoice.docx".to_string()));
        assert_eq!(extract_pattern("find the file called taxes"), Some("taxes".to_string()));
        assert_eq!(extract_pattern("find something"), None);
    }

    #[test]
    fn extracts_backticked_commands() {
        assert_eq!(extract_backticked("run `df -h` for me"), Some("df -h".to_string()));
        assert_eq!(extract_backticked("no command here"), None);
        assert_eq!(extract_backticked("```bash\nls\n```"), None);
    }

    #[test]
    fn strips_request_boilerplate() {
        assert_eq!(
            extract_search_query("Can you search for the latest Fedora release?"),
            "the latest Fedora release"
        );
        assert_eq!(extract_search_query("search engine tips"), "search engine tips");
        assert_eq!(
            extract_fact("Please remember that my dog is called Rex"),
            "my dog is called Rex"
        );
    }

    #[test]
    fn resolve_requires_every_slot() {
        assert_eq!(
            resolve("list_directory", "other", "other", "list /tmp"),
            Ok(DirectCall::ListDir { path: "/tmp".to_string() })
        );
        assert!(resolve("list_directory", "other", "other", "list something").is_err());
        assert!(resolve("list_directory", "other", "other", "list /definitely/not/here").is_err());
        assert!(resolve("system_info", "other", "other", "how is my disk").is_err());
        assert_eq!(
            resolve("system_info", "memory_usage", "other", "how much ram"),
            Ok(DirectCall::Command { command: "free -h".to_string() })
        );
        assert!(resolve("run_command", "other", "other", "run `rm -rf x`").is_err());
        assert!(resolve("write_file", "other", "other", "anything").is_err());
    }

    #[test]
    fn remember_request_detection_requires_a_real_trigger() {
        assert_eq!(
            looks_like_remember_request("Please remember that my dog Rex is a German Shepherd"),
            Some("my dog Rex is a German Shepherd".to_string())
        );
        assert_eq!(
            looks_like_remember_request("Atlas, don't forget I prefer dark mode"),
            Some("I prefer dark mode".to_string())
        );
        assert_eq!(
            looks_like_remember_request("keep in mind the deploy is on Friday"),
            Some("the deploy is on Friday".to_string())
        );
        // A bare softener must never be mistaken for remember-intent.
        assert_eq!(looks_like_remember_request("please turn off the firewall"), None);
        assert_eq!(looks_like_remember_request("atlas, what time is it"), None);
        assert_eq!(looks_like_remember_request("remember"), None);
        // Questions and curly apostrophes.
        assert_eq!(looks_like_remember_request("Remember when we set up the firewall?"), None);
        assert_eq!(looks_like_remember_request("remember what I asked you yesterday"), None);
        assert_eq!(
            looks_like_remember_request("Don\u{2019}t forget that Rex is a German Shepherd"),
            Some("Rex is a German Shepherd".to_string())
        );
    }

    #[test]
    fn mutation_backstop_is_conservative() {
        assert!(looks_like_mutation_request("delete the old file and make a report"));
        assert!(looks_like_mutation_request("install ripgrep"));
        assert!(looks_like_mutation_request("turn off the firewall"));
        assert!(!looks_like_mutation_request("what is the latest Fedora release"));
        assert!(!looks_like_mutation_request("make a powerpoint about Linux"));
    }

    #[test]
    fn code_block_survives_backticks_in_content() {
        let block = code_block("a ``` b", "text");
        assert!(block.starts_with("````text"));
        assert!(block.ends_with("````"));
    }
}
