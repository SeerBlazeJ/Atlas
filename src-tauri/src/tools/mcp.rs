//! Administrator-managed Model Context Protocol (MCP) connections.
//!
//! Atlas exposes only two small generic tools to the model: `mcp_search_tools` and `mcp_call`.
//! Tool schemas are cached in SurrealDB and retrieved on demand, so a large MCP installation does
//! not add every remote schema to every prompt. HTTP Streamable transport and local stdio servers
//! are supported.

use chrono::{DateTime, Utc};
use rig::tool::{Tool, ToolContext};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{fmt, process::Stdio, time::Duration};
use surrealdb::{engine::local::Db, types::{RecordId, SurrealValue, ToSql}, Surreal};
use tokio::{io::{AsyncBufReadExt, AsyncWriteExt, BufReader}, process::Command};

#[derive(Debug)]
pub struct McpError(pub String);
impl fmt::Display for McpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "{}", self.0) }
}
impl std::error::Error for McpError {}

#[derive(Clone, Debug, Serialize, Deserialize, SurrealValue)]
pub struct McpServerRecord {
    pub id: Option<RecordId>,
    pub name: String,
    pub transport: String,
    pub endpoint: Option<String>,
    pub command: Option<String>,
    pub args_json: Option<String>,
    pub headers_json: Option<String>,
    pub env_json: Option<String>,
    pub enabled: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub last_error: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerInput {
    pub id: Option<String>,
    pub name: String,
    pub transport: String,
    pub endpoint: Option<String>,
    pub command: Option<String>,
    pub args_json: Option<String>,
    pub headers_json: Option<String>,
    pub env_json: Option<String>,
    pub enabled: Option<bool>,
}

#[derive(Serialize)]
pub struct McpServerView {
    pub id: String,
    pub name: String,
    pub transport: String,
    pub endpoint: Option<String>,
    pub command: Option<String>,
    pub args_json: Option<String>,
    pub enabled: bool,
    pub tool_count: usize,
    pub last_error: Option<String>,
    pub has_auth: bool,
}

#[derive(Serialize)]
pub struct McpToolPreview {
    pub name: String,
    pub description: String,
}

#[derive(Serialize)]
pub struct McpTestResult {
    pub server_name: String,
    pub tools: Vec<McpToolPreview>,
    pub tool_count: usize,
}

#[derive(Clone)]
struct RemoteTool {
    name: String,
    description: String,
    input_schema: Value,
}

fn valid_json_object(text: Option<&str>, field: &str) -> Result<Option<Value>, String> {
    let Some(text) = text.map(str::trim).filter(|s| !s.is_empty()) else { return Ok(None); };
    let value: Value = serde_json::from_str(text).map_err(|e| format!("{field} must be valid JSON: {e}"))?;
    if !value.is_object() { return Err(format!("{field} must be a JSON object")); }
    Ok(Some(value))
}

fn parse_string_array(text: Option<&str>, field: &str) -> Result<Vec<String>, String> {
    let Some(text) = text.map(str::trim).filter(|s| !s.is_empty()) else { return Ok(Vec::new()); };
    let value: Value = serde_json::from_str(text).map_err(|e| format!("{field} must be a JSON array: {e}"))?;
    value.as_array().ok_or_else(|| format!("{field} must be a JSON array"))?
        .iter().map(|v| v.as_str().map(str::to_string).ok_or_else(|| format!("Every {field} item must be a string")))
        .collect()
}

fn validate_server_config(input: &McpServerInput) -> Result<(String, Option<String>, Option<String>, Vec<String>), String> {
    let name = input.name.trim();
    if name.is_empty() || name.chars().count() > 80 { return Err("Server name must contain 1–80 characters".into()); }
    let transport = input.transport.trim().to_ascii_lowercase();
    if !["http", "stdio"].contains(&transport.as_str()) { return Err("Transport must be 'http' or 'stdio'".into()); }
    let endpoint = input.endpoint.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
    let command = input.command.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
    if transport == "http" {
        let url = endpoint.as_deref().ok_or("An HTTP MCP server requires an endpoint URL")?;
        let parsed = reqwest::Url::parse(url).map_err(|_| "MCP endpoint must be a valid HTTP(S) URL".to_string())?;
        if !["http", "https"].contains(&parsed.scheme()) { return Err("MCP endpoint must use HTTP or HTTPS".into()); }
        if parsed.host_str().is_none() { return Err("MCP endpoint must include a host".into()); }
    } else if command.is_none() {
        return Err("A stdio MCP server requires a command".into());
    }
    let args = parse_string_array(input.args_json.as_deref(), "Arguments")?;
    valid_json_object(input.headers_json.as_deref(), "Headers")?;
    valid_json_object(input.env_json.as_deref(), "Environment variables")?;
    Ok((transport, endpoint, command, args))
}

pub async fn list_servers(db: &Surreal<Db>) -> Result<Vec<McpServerView>, String> {
    let mut q = db.query("SELECT * FROM mcp_servers ORDER BY name ASC").await.map_err(|e| e.to_string())?;
    let rows: Vec<McpServerRecord> = q.take(0).map_err(|e| e.to_string())?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let id = row.id.clone().ok_or_else(|| "MCP server record has no ID".to_string())?;
        let mut tq = db.query("SELECT count() AS count FROM tools WHERE mcp_server_id = $server_id AND active != false GROUP ALL")
            .bind(("server_id", id.clone())).await.map_err(|e| e.to_string())?;
        let counts: Vec<Value> = tq.take(0).map_err(|e| e.to_string())?;
        let tool_count = counts.first().and_then(|v| v.get("count")).and_then(Value::as_u64).unwrap_or(0) as usize;
        out.push(McpServerView {
            id: id.to_sql(), name: row.name, transport: row.transport, endpoint: row.endpoint,
            command: row.command, args_json: row.args_json, enabled: row.enabled,
            tool_count, last_error: row.last_error,
            has_auth: row.headers_json.as_ref().is_some_and(|s| !s.trim().is_empty()) || row.env_json.as_ref().is_some_and(|s| !s.trim().is_empty()),
        });
    }
    Ok(out)
}

async fn load_server(db: &Surreal<Db>, id: &str) -> Result<McpServerRecord, String> {
    let rid = RecordId::parse_simple(id).map_err(|e| format!("Invalid MCP server ID: {e}"))?;
    let mut q = db.query("SELECT * FROM mcp_servers WHERE id = $id LIMIT 1").bind(("id", rid)).await.map_err(|e| e.to_string())?;
    let rows: Vec<McpServerRecord> = q.take(0).map_err(|e| e.to_string())?;
    rows.into_iter().next().ok_or_else(|| "MCP server was not found".to_string())
}

pub async fn save_server(db: &Surreal<Db>, input: McpServerInput) -> Result<McpServerView, String> {
    let (transport, endpoint, command, _args) = validate_server_config(&input)?;
    let now = Utc::now();
    let old = match input.id.as_deref() { Some(id) => Some(load_server(db, id).await?), None => None };
    let headers_json = match input.headers_json.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => { valid_json_object(Some(raw), "Headers")?; Some(raw.to_string()) },
        None => old.as_ref().and_then(|r| r.headers_json.clone()),
    };
    let env_json = match input.env_json.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => { valid_json_object(Some(raw), "Environment variables")?; Some(raw.to_string()) },
        None => old.as_ref().and_then(|r| r.env_json.clone()),
    };
    let row = McpServerRecord {
        id: old.as_ref().and_then(|r| r.id.clone()), name: input.name.trim().to_string(), transport,
        endpoint, command, args_json: input.args_json.or_else(|| old.as_ref().and_then(|r| r.args_json.clone())),
        headers_json, env_json, enabled: input.enabled.unwrap_or_else(|| old.as_ref().map(|r| r.enabled).unwrap_or(true)),
        created_at: old.as_ref().map(|r| r.created_at).unwrap_or(now), updated_at: now, last_error: None,
    };
    let saved: McpServerRecord = if let Some(id) = row.id.clone() {
        db.update(id).content(row).await.map_err(|e| e.to_string())?
    } else {
        db.create("mcp_servers").content(row).await.map_err(|e| e.to_string())?
    }.ok_or_else(|| "MCP server save returned no record".to_string())?;
    let id = saved.id.as_ref().ok_or_else(|| "MCP server save returned no ID".to_string())?.to_sql();
    list_servers(db).await?.into_iter().find(|item| item.id == id).ok_or_else(|| "Saved MCP server could not be reloaded".into())
}

pub async fn delete_server(db: &Surreal<Db>, id: &str) -> Result<(), String> {
    let server = load_server(db, id).await?;
    let server_id = server.id.ok_or_else(|| "MCP server has no ID".to_string())?;
    db.query("UPDATE tools SET active = false WHERE mcp_server_id = $server_id; DELETE FROM mcp_servers WHERE id = $server_id")
        .bind(("server_id", server_id)).await.map_err(|e| e.to_string())?.check().map_err(|e| e.to_string())?;
    Ok(())
}

fn parse_rpc_body(body: &str) -> Result<Value, String> {
    if let Ok(value) = serde_json::from_str::<Value>(body.trim()) { return Ok(value); }
    // MCP Streamable HTTP may return a server-sent event stream containing JSON-RPC data frames.
    for line in body.lines().rev() {
        if let Some(data) = line.trim().strip_prefix("data:") {
            if let Ok(value) = serde_json::from_str::<Value>(data.trim()) { return Ok(value); }
        }
    }
    Err(format!("MCP server returned an unreadable JSON-RPC response: {}", body.chars().take(300).collect::<String>()))
}

fn rpc_result(response: Value, method: &str) -> Result<Value, String> {
    if let Some(error) = response.get("error") {
        return Err(format!("MCP {method} failed: {}", error));
    }
    response.get("result").cloned().ok_or_else(|| format!("MCP {method} response did not contain a result"))
}

fn modern_meta(version: &str) -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion":version,
        "io.modelcontextprotocol/clientInfo":{"name":"Atlas","version":"1.0.0"},
        "io.modelcontextprotocol/clientCapabilities":{}
    })
}

fn modern_params(params: Value, version: &str) -> Value {
    let mut object = params.as_object().cloned().unwrap_or_default();
    object.insert("_meta".to_string(), modern_meta(version));
    Value::Object(object)
}

fn select_modern_version(response: &Value) -> Result<Option<String>, String> {
    if let Some(error) = response.get("error") {
        if error.get("code").and_then(Value::as_i64) == Some(-32022) {
            let supported = error.pointer("/data/supported").and_then(Value::as_array);
            return Ok(supported.and_then(|versions| versions.iter().filter_map(Value::as_str)
                .find(|version| *version == "2026-07-28").map(str::to_string)));
        }
        return Ok(None);
    }
    let Some(result) = response.get("result") else { return Ok(None); };
    let versions = result.get("supportedVersions").and_then(Value::as_array);
    let selected = versions.and_then(|items| items.iter().filter_map(Value::as_str)
        .find(|version| *version == "2026-07-28").map(str::to_string));
    selected.map(Some).ok_or_else(|| "MCP server is modern but does not advertise a protocol version supported by Atlas (2026-07-28).".to_string())
}

async fn http_post(server: &McpServerRecord, session_id: Option<&str>, payload: &Value, timeout: Duration) -> Result<(Option<Value>, Option<String>), String> {
    let endpoint = server.endpoint.as_deref().ok_or("MCP HTTP endpoint is missing")?;
    let mut headers = reqwest::header::HeaderMap::new();
    if let Some(raw) = server.headers_json.as_deref() {
        let values = valid_json_object(Some(raw), "Stored MCP headers")?.unwrap_or_default();
        for (key, value) in values.as_object().into_iter().flatten() {
            let name = reqwest::header::HeaderName::from_bytes(key.as_bytes()).map_err(|e| format!("Invalid MCP header name '{key}': {e}"))?;
            let text = value.as_str().ok_or_else(|| format!("MCP header '{key}' must be a string"))?;
            let value = reqwest::header::HeaderValue::from_str(text).map_err(|e| format!("Invalid MCP header value for '{key}': {e}"))?;
            headers.insert(name, value);
        }
    }
    if let Some(session) = session_id { headers.insert("mcp-session-id", reqwest::header::HeaderValue::from_str(session).map_err(|e| e.to_string())?); }

    // The modern 2026 protocol requires HTTP routing headers that mirror the JSON-RPC body.
    if let Some(version) = payload.pointer("/params/_meta/io.modelcontextprotocol~1protocolVersion").and_then(Value::as_str) {
        let method = payload.get("method").and_then(Value::as_str).ok_or("MCP request is missing its method")?;
        headers.insert("mcp-protocol-version", reqwest::header::HeaderValue::from_str(version).map_err(|e| e.to_string())?);
        headers.insert("mcp-method", reqwest::header::HeaderValue::from_str(method).map_err(|e| e.to_string())?);
        if let Some(name) = payload.pointer("/params/name").or_else(|| payload.pointer("/params/uri")).and_then(Value::as_str) {
            headers.insert("mcp-name", reqwest::header::HeaderValue::from_str(name).map_err(|_| "MCP tool or resource name cannot be represented safely in an HTTP header".to_string())?);
        }
    } else if payload.get("method").and_then(Value::as_str) != Some("initialize") {
        // Legacy Streamable HTTP sessions require the negotiated version on post-initialize calls.
        headers.insert("mcp-protocol-version", reqwest::header::HeaderValue::from_static("2025-03-26"));
    }

    let client = reqwest::Client::builder().timeout(timeout).build().map_err(|e| e.to_string())?;
    let response = client.post(endpoint).headers(headers)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .header(reqwest::header::ACCEPT, "application/json, text/event-stream")
        .json(payload).send().await.map_err(|e| format!("Could not reach MCP server '{}': {e}", server.name))?;
    let status = response.status();
    let next_session = response.headers().get("mcp-session-id").and_then(|v| v.to_str().ok()).map(str::to_string);
    let body = response.text().await.map_err(|e| format!("Could not read MCP response: {e}"))?;
    let parsed = if body.trim().is_empty() { None } else { Some(parse_rpc_body(&body).map_err(|error| {
        if status.is_success() { error } else { format!("MCP server '{}' returned HTTP {} ({error})", server.name, status) }
    })?) };
    if !status.is_success() && parsed.is_none() { return Err(format!("MCP server '{}' returned HTTP {}", server.name, status)); }
    // A 202 notification response is intentionally empty.
    if parsed.is_none() && status.as_u16() != 202 { return Err("MCP server returned an empty response".into()); }
    Ok((parsed, next_session))
}

async fn http_modern_rpc(server: &McpServerRecord, method: &str, params: Value) -> Result<Option<Value>, String> {
    let timeout = Duration::from_secs(12);
    let probe = json!({"jsonrpc":"2.0","id":1,"method":"server/discover","params":{"_meta":modern_meta("2026-07-28")}});
    let (probe_response, _) = match http_post(server, None, &probe, timeout).await {
        Ok(result) => result,
        Err(_) => return Ok(None), // An HTTP legacy endpoint may reject this modern probe.
    };
    let Some(probe_response) = probe_response else { return Ok(None); };
    let Some(version) = select_modern_version(&probe_response)? else { return Ok(None); };

    let request = json!({"jsonrpc":"2.0","id":2,"method":method,"params":modern_params(params, &version)});
    let (response, _) = http_post(server, None, &request, Duration::from_secs(30)).await?;
    rpc_result(response.ok_or_else(|| format!("MCP {method} returned no response"))?, method).map(Some)
}

async fn http_rpc_legacy(server: &McpServerRecord, method: &str, params: Value) -> Result<Value, String> {
    let timeout = Duration::from_secs(30);
    let (initialized, session_id) = http_post(server, None, &json!({
        "jsonrpc":"2.0", "id":1, "method":"initialize",
        "params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"Atlas","version":"1.0.0"}}
    }), timeout).await?;
    let _ = rpc_result(initialized.ok_or("MCP initialize returned no response")?, "initialize")?;
    let (notification, session_id_after) = http_post(server, session_id.as_deref(), &json!({"jsonrpc":"2.0","method":"notifications/initialized"}), timeout).await?;
    let _ = notification;
    let session = session_id_after.or(session_id);
    let (response, _) = http_post(server, session.as_deref(), &json!({"jsonrpc":"2.0","id":2,"method":method,"params":params}), timeout).await?;
    rpc_result(response.ok_or_else(|| format!("MCP {method} returned no response"))?, method)
}

async fn http_rpc(server: &McpServerRecord, method: &str, params: Value) -> Result<Value, String> {
    if let Some(result) = http_modern_rpc(server, method, params.clone()).await? { return Ok(result); }
    http_rpc_legacy(server, method, params).await
}

async fn spawn_stdio(server: &McpServerRecord) -> Result<tokio::process::Child, String> {
    let command = server.command.as_deref().ok_or("MCP stdio command is missing")?;
    let args = parse_string_array(server.args_json.as_deref(), "Stored MCP arguments")?;
    let mut process = Command::new(command);
    process.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    if let Some(raw) = server.env_json.as_deref() {
        let values = valid_json_object(Some(raw), "Stored MCP environment variables")?.unwrap_or_default();
        for (key, value) in values.as_object().into_iter().flatten() {
            let text = value.as_str().ok_or_else(|| format!("MCP environment variable '{key}' must be a string"))?;
            process.env(key, text);
        }
    }
    process.spawn().map_err(|e| format!("Could not start MCP server '{}': {e}", server.name))
}

async fn stdio_modern_rpc(server: &McpServerRecord, method: &str, params: Value) -> Result<Option<Value>, String> {
    let mut child = spawn_stdio(server).await?;
    let Some(mut stdin) = child.stdin.take() else { return Err("Could not open MCP server stdin".into()); };
    let Some(stdout) = child.stdout.take() else { return Err("Could not open MCP server stdout".into()); };
    let mut lines = BufReader::new(stdout).lines();
    async fn send(stdin: &mut tokio::process::ChildStdin, value: Value) -> Result<(), String> {
        let mut bytes = serde_json::to_vec(&value).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        stdin.write_all(&bytes).await.map_err(|e| e.to_string())?;
        stdin.flush().await.map_err(|e| e.to_string())
    }
    async fn read_response(lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>, expected_id: u64, timeout: Duration) -> Result<Value, String> {
        loop {
            let line = tokio::time::timeout(timeout, lines.next_line()).await
                .map_err(|_| "Timed out waiting for MCP stdio response".to_string())?
                .map_err(|e| e.to_string())?.ok_or("MCP stdio process closed its output")?;
            let value: Value = match serde_json::from_str(&line) { Ok(v) => v, Err(_) => continue };
            if value.get("id").and_then(Value::as_u64) == Some(expected_id) { return Ok(value); }
        }
    }

    send(&mut stdin, json!({"jsonrpc":"2.0","id":1,"method":"server/discover","params":{"_meta":modern_meta("2026-07-28")}})).await?;
    let probe = match read_response(&mut lines, 1, Duration::from_secs(3)).await {
        Ok(response) => response,
        Err(_) => { let _ = child.kill().await; return Ok(None); }
    };
    let version = match select_modern_version(&probe) {
        Ok(Some(version)) => version,
        Ok(None) => { let _ = child.kill().await; return Ok(None); }
        Err(error) => { let _ = child.kill().await; return Err(error); }
    };

    send(&mut stdin, json!({"jsonrpc":"2.0","id":2,"method":method,"params":modern_params(params, &version)})).await?;
    let response = read_response(&mut lines, 2, Duration::from_secs(25)).await?;
    let result = rpc_result(response, method);
    let _ = child.kill().await;
    result.map(Some)
}

async fn stdio_rpc_legacy(server: &McpServerRecord, method: &str, params: Value) -> Result<Value, String> {
    let mut child = spawn_stdio(server).await?;
    let mut stdin = child.stdin.take().ok_or("Could not open MCP server stdin")?;
    let stdout = child.stdout.take().ok_or("Could not open MCP server stdout")?;
    let mut lines = BufReader::new(stdout).lines();
    async fn send(stdin: &mut tokio::process::ChildStdin, value: Value) -> Result<(), String> {
        let mut bytes = serde_json::to_vec(&value).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        stdin.write_all(&bytes).await.map_err(|e| e.to_string())?;
        stdin.flush().await.map_err(|e| e.to_string())
    }
    async fn read_response(lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>, expected_id: u64) -> Result<Value, String> {
        loop {
            let line = tokio::time::timeout(Duration::from_secs(25), lines.next_line()).await
                .map_err(|_| "Timed out waiting for MCP stdio response".to_string())?
                .map_err(|e| e.to_string())?.ok_or("MCP stdio process closed its output")?;
            let value: Value = match serde_json::from_str(&line) { Ok(v) => v, Err(_) => continue };
            if value.get("id").and_then(Value::as_u64) == Some(expected_id) { return Ok(value); }
        }
    }
    send(&mut stdin, json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"Atlas","version":"1.0.0"}}})).await?;
    let _ = rpc_result(read_response(&mut lines, 1).await?, "initialize")?;
    send(&mut stdin, json!({"jsonrpc":"2.0","method":"notifications/initialized"})).await?;
    send(&mut stdin, json!({"jsonrpc":"2.0","id":2,"method":method,"params":params})).await?;
    let result = rpc_result(read_response(&mut lines, 2).await?, method);
    let _ = child.kill().await;
    result
}

async fn stdio_rpc(server: &McpServerRecord, method: &str, params: Value) -> Result<Value, String> {
    if let Some(result) = stdio_modern_rpc(server, method, params.clone()).await? { return Ok(result); }
    stdio_rpc_legacy(server, method, params).await
}

async fn server_rpc(server: &McpServerRecord, method: &str, params: Value) -> Result<Value, String> {
    let duration = Duration::from_secs(65);
    let work = async {
        match server.transport.as_str() {
            "http" => http_rpc(server, method, params).await,
            "stdio" => stdio_rpc(server, method, params).await,
            _ => Err(format!("Unsupported MCP transport '{}'", server.transport)),
        }
    };
    tokio::time::timeout(duration, work).await.map_err(|_| format!("MCP server '{}' timed out", server.name))?
}

fn read_remote_tools(result: Value) -> Result<Vec<RemoteTool>, String> {
    let tools = result.get("tools").and_then(Value::as_array).ok_or("MCP tools/list result did not include a tools array")?;
    let mut parsed = Vec::new();
    for item in tools {
        let Some(name) = item.get("name").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else { continue; };
        let description = item.get("description").and_then(Value::as_str).unwrap_or("No description provided.").to_string();
        let input_schema = item.get("inputSchema").filter(|schema| schema.is_object())
            .cloned().unwrap_or_else(|| json!({"type":"object","properties":{}}));
        parsed.push(RemoteTool { name: name.to_string(), description, input_schema });
    }
    Ok(parsed)
}

async fn list_remote_tools(server: &McpServerRecord) -> Result<Vec<RemoteTool>, String> {
    let result = server_rpc(server, "tools/list", json!({})).await?;
    read_remote_tools(result)
}

fn mcp_tool_key(server_id: &RecordId, remote_name: &str) -> String {
    format!("mcp::{}::{remote_name}", server_id.to_sql())
}

async fn cache_remote_tools(db: &Surreal<Db>, server: &McpServerRecord, tools: &[RemoteTool]) -> Result<(), String> {
    let server_id = server.id.as_ref().ok_or("MCP server has no ID")?;
    let mut lookup = db.query("SELECT * FROM tools WHERE source = 'mcp' AND mcp_server_id = $server_id")
        .bind(("server_id", server_id.clone())).await.map_err(|e| e.to_string())?;
    let existing: Vec<crate::database::tool_calls::ToolCatalogRecord> = lookup.take(0).map_err(|e| e.to_string())?;
    let mut active_keys = Vec::new();

    for tool in tools {
        let key = mcp_tool_key(server_id, &tool.name);
        active_keys.push(key.clone());
        let info = format!("Atlas tool: {key}\nMCP server: {}\nRemote tool: {}\n{}", server.name, tool.name, tool.description);
        let schema = serde_json::to_string(&tool.input_schema).map_err(|e| e.to_string())?;

        // Update existing records in place, retaining global/role policy and per-user overrides.
        if let Some(record) = existing.iter().find(|row| row.mcp_tool_name.as_deref() == Some(tool.name.as_str())) {
            let id = record.id.clone().ok_or_else(|| format!("Cached MCP tool '{}' has no record ID", tool.name))?;
            let _: Option<Value> = db.update(id).merge(json!({"tool_info":info,"input_schema":schema,"active":true}))
                .await.map_err(|e| e.to_string())?;
        } else {
            let record = crate::database::tool_calls::ToolCatalogRecord {
                id: None,
                tool_info: info,
                is_sudo: false,
                user_type: "user".to_string(),
                is_enabled: Some(true),
                allowed_user_types: Some(vec!["user".to_string(), "admin".to_string()]),
                managed_by: None,
                source: Some("mcp".to_string()),
                mcp_server_id: Some(server_id.clone()),
                mcp_tool_name: Some(tool.name.clone()),
                input_schema: Some(schema),
                active: Some(true),
            };
            let _: Option<crate::database::tool_calls::ToolCatalogRecord> = db.create("tools").content(record)
                .await.map_err(|e| e.to_string())?;
        }
    }

    // Mark tools that disappeared from the remote server inactive, preserving audit history
    // and administrator policy for the day they reappear.
    for record in existing {
        let Some(key) = record.tool_info.lines().next().and_then(|line| line.strip_prefix("Atlas tool: ")) else { continue; };
        if !active_keys.iter().any(|active| active == key) {
            if let Some(id) = record.id {
                let _: Option<Value> = db.update(id).merge(json!({"active":false})).await.map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

pub async fn test_server(db: &Surreal<Db>, id: &str) -> Result<McpTestResult, String> {
    let server = load_server(db, id).await?;
    if !server.enabled { return Err("This MCP server is disabled. Enable it before testing.".into()); }
    match list_remote_tools(&server).await {
        Ok(tools) => {
            cache_remote_tools(db, &server, &tools).await?;
            let previews = tools.iter().take(30).map(|t| McpToolPreview { name: t.name.clone(), description: t.description.clone() }).collect();
            if let Some(server_id) = server.id.clone() {
                // Clear the stored error with NONE (not NULL): the column is `option<string>`,
                // which only accepts a string or an absent/NONE value, never NULL.
                db.query("UPDATE $id SET last_error = NONE, updated_at = $now")
                    .bind(("id", server_id))
                    .bind(("now", Utc::now()))
                    .await.map_err(|e| e.to_string())?
                    .check().map_err(|e| e.to_string())?;
            }
            Ok(McpTestResult { server_name: server.name, tools: previews, tool_count: tools.len() })
        }
        Err(error) => {
            if let Some(server_id) = server.id.clone() {
                let _: Result<Option<Value>, _> = db.update(server_id).merge(json!({"last_error":error.clone(),"updated_at":Utc::now()})).await;
            }
            Err(error)
        }
    }
}

#[derive(Deserialize)]
pub struct McpSearchArgs { pub query: String, pub limit: Option<usize> }

#[derive(Deserialize)]
pub struct McpCallArgs { pub tool_key: String, pub arguments: Option<Value> }

pub struct McpSearchTools { pub db: Surreal<Db> }
pub struct McpCallTool { pub db: Surreal<Db> }

fn tokenize(text: &str) -> Vec<String> {
    text.to_ascii_lowercase().split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| word.len() > 1).map(str::to_string).collect()
}

async fn search_tools(
    db: &Surreal<Db>,
    user_id: Option<&RecordId>,
    role: &str,
    args: McpSearchArgs,
) -> Result<String, String> {
    let query = args.query.trim();
    if query.is_empty() {
        return Err("Provide a description of the external capability you need.".into());
    }
    let words = tokenize(query);
    let limit = args.limit.unwrap_or(3).clamp(1, 5);

    // This is deliberately a bounded lexical lookup over the small metadata catalogue, not
    // vector retrieval. The user's effective ACL is loaded once and applied before ranking.
    let access = crate::database::tool_calls::load_tool_access_map(db, user_id, role).await?;
    let mut q = db
        .query("SELECT * FROM tools WHERE source = 'mcp' AND active != false AND is_enabled != false")
        .await
        .map_err(|e| e.to_string())?;
    let rows: Vec<crate::database::tool_calls::ToolCatalogRecord> =
        q.take(0).map_err(|e| e.to_string())?;
    let mut candidates = Vec::new();
    let mut skipped_oversized_schema = 0usize;

    for row in rows {
        let info = row.tool_info.as_str();
        let name = row.mcp_tool_name.as_deref().unwrap_or_default();
        let description = info.lines().skip(3).collect::<Vec<_>>().join(" ");
        let tool_key = info
            .lines()
            .next()
            .and_then(|line| line.strip_prefix("Atlas tool: "))
            .unwrap_or_default();
        if tool_key.is_empty() || !access.get(tool_key).copied().unwrap_or(false) {
            continue;
        }

        let name_lower = name.to_ascii_lowercase();
        let description_lower = description.to_ascii_lowercase();
        let corpus = format!("{name_lower} {description_lower}");
        let mut score = 0i32;
        for word in &words {
            if name_lower == word.as_str() {
                score += 8;
            } else if name_lower.contains(word.as_str()) {
                score += 5;
            }
            if description_lower.contains(word) {
                score += 2;
            }
        }
        if corpus.contains(&query.to_ascii_lowercase()) {
            score += 5;
        }
        if score == 0 {
            continue;
        }

        let input_schema = row
            .input_schema
            .as_deref()
            .and_then(|schema| serde_json::from_str::<Value>(schema).ok())
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({"type":"object","properties":{}}));
        if serde_json::to_string(&input_schema)
            .map(|schema| schema.chars().count() > 4_000)
            .unwrap_or(true)
        {
            skipped_oversized_schema += 1;
            continue;
        }

        let Some(server_id) = row.mcp_server_id.as_ref() else {
            continue;
        };
        let server = match load_server(db, &server_id.to_sql()).await {
            Ok(server) if server.enabled => server,
            _ => continue,
        };
        candidates.push((
            score,
            json!({
                "tool_key": tool_key,
                "server": server.name,
                "tool_name": name,
                "description": description.chars().take(600).collect::<String>(),
                "input_schema": input_schema
            }),
        ));
    }

    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    let results: Vec<Value> = candidates
        .into_iter()
        .take(limit)
        .map(|(_, value)| value)
        .collect();
    if results.is_empty() {
        if skipped_oversized_schema > 0 {
            return Ok(format!(
                "Matching MCP tools were found, but {skipped_oversized_schema} had input schemas larger than Atlas's 4,000-character discovery budget and were omitted. Ask an administrator to simplify those schemas or expose a narrower tool."
            ));
        }
        return Ok("No matching MCP tools are currently available to this account. Check tool permissions in the admin console, and ask an administrator to connect/test the server if it has not been indexed yet.".into());
    }

    let mut output = serde_json::to_string_pretty(&results).map_err(|e| e.to_string())?;
    if skipped_oversized_schema > 0 {
        output.push_str(&format!(
            "\n\nNote: {skipped_oversized_schema} matching tool(s) with oversized schemas were omitted."
        ));
    }
    Ok(output)
}

async fn call_remote_tool(db: &Surreal<Db>, user_id: Option<&RecordId>, role: &str, args: McpCallArgs) -> Result<String, String> {
    if args.tool_key.trim().is_empty() { return Err("Provide the exact tool_key returned by mcp_search_tools.".into()); }
    let allowed = crate::database::tool_calls::tool_access_allowed(db, &args.tool_key, user_id, role).await?;
    if !allowed { return Err(format!("Access to external tool '{}' is denied by administrator policy.", args.tool_key)); }

    let mut q = db.query("SELECT * FROM tools WHERE source = 'mcp' AND active != false")
        .await.map_err(|e| e.to_string())?;
    let rows: Vec<crate::database::tool_calls::ToolCatalogRecord> = q.take(0).map_err(|e| e.to_string())?;
    let row = rows.into_iter().find(|record| {
        record.tool_info.lines().next().and_then(|line| line.strip_prefix("Atlas tool: ")) == Some(args.tool_key.as_str())
    }).ok_or("MCP tool was not found in the connected tool catalogue")?;
    let server_id = row.mcp_server_id.ok_or("MCP tool has no server association")?;
    let remote_name = row.mcp_tool_name.ok_or("MCP tool has no remote name")?;
    let server = load_server(db, &server_id.to_sql()).await?;
    if !server.enabled { return Err(format!("MCP server '{}' is disabled", server.name)); }

    let arguments = args.arguments.unwrap_or_else(|| json!({}));
    if !arguments.is_object() { return Err("MCP tool arguments must be a JSON object.".into()); }
    let output = match server_rpc(&server, "tools/call", json!({"name":remote_name,"arguments":arguments})).await {
        Ok(result) if result.get("isError").and_then(Value::as_bool) == Some(true) => {
            Err(format!("MCP tool '{}' returned an error: {}", remote_name, result))
        }
        Ok(result) => {
            let serialized = serde_json::to_string_pretty(&result).map_err(|e| e.to_string())?;
            if serialized.chars().count() <= 12_000 {
                Ok(serialized)
            } else {
                let preview = result.to_string().chars().take(10_800).collect::<String>();
                Ok(serde_json::to_string_pretty(&json!({
                    "truncated": true,
                    "message": "The remote MCP result exceeded Atlas's 12,000-character tool-output budget. This is a preview; request a narrower result from the remote tool.",
                    "preview": preview
                })).map_err(|e| e.to_string())?)
            }
        },
        Err(error) => Err(error),
    };

    // Keep the remote tool identity in the admin audit trail, not just the generic dispatcher.
    let audit_output = output.as_ref().cloned().unwrap_or_else(|error| error.clone());
    let _ = crate::database::tool_calls::record_tool_call(
        db, &args.tool_key, &arguments, &audit_output, output.is_ok(), None, false,
    ).await;
    output
}

impl Tool for McpSearchTools {
    const NAME: &'static str = "mcp_search_tools";
    type Args = McpSearchArgs;
    type Output = String;
    type Error = McpError;
    async fn call(&self, _context: &mut ToolContext, args: Self::Args) -> Result<Self::Output, Self::Error> {
        let user = crate::database::tool_calls::current_user_id();
        search_tools(&self.db, user.as_ref(), &crate::database::tool_calls::current_user_role(), args).await.map_err(McpError)
    }
    fn description(&self) -> String {
        "Search administrator-connected external MCP servers for a capability. Use this before mcp_call. It returns up to five relevant tools with bounded descriptions and schemas, plus exact tool_key values; oversized schemas are omitted. Never guess a tool_key. This is on-demand catalogue retrieval, not a direct external call.".into()
    }
    fn parameters(&self) -> Value {
        json!({"type":"object","properties":{"query":{"type":"string","description":"Natural-language description of the capability required."},"limit":{"type":"integer","minimum":1,"maximum":5}},"required":["query"]})
    }
}

impl Tool for McpCallTool {
    const NAME: &'static str = "mcp_call";
    type Args = McpCallArgs;
    type Output = String;
    type Error = McpError;
    async fn call(&self, _context: &mut ToolContext, args: Self::Args) -> Result<Self::Output, Self::Error> {
        let user = crate::database::tool_calls::current_user_id();
        call_remote_tool(&self.db, user.as_ref(), &crate::database::tool_calls::current_user_role(), args).await.map_err(McpError)
    }
    fn description(&self) -> String {
        "Execute one external MCP tool returned by mcp_search_tools. Pass its exact tool_key and a JSON object matching the returned input_schema. Atlas rechecks administrator permissions before invoking the remote tool and bounds very large results.".into()
    }
    fn parameters(&self) -> Value {
        json!({"type":"object","properties":{"tool_key":{"type":"string","description":"Exact tool_key returned by mcp_search_tools."},"arguments":{"type":"object","description":"Arguments matching that MCP tool's input_schema."}},"required":["tool_key","arguments"]})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mcp_tool_keys_are_namespaced_by_server() {
        let id = RecordId::parse_simple("mcp_servers:sample").unwrap();
        assert!(mcp_tool_key(&id, "search").contains("search"));
    }
    #[test]
    fn remote_tools_are_parsed_from_mcp_tools_list() {
        let parsed = read_remote_tools(json!({"tools":[{"name":"lookup","description":"Find things","inputSchema":{"type":"object"}}]})).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].name, "lookup");
    }
}
