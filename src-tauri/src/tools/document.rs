//! General-purpose rich document creation.
//!
//! Pipeline:
//!   1. the SLM supplies strict typed JSON content blocks;
//!   2. Rust validates the complete DocumentSpec;
//!   3. a fixed Python renderer converts the specification into DOCX/PDF/PPTX;
//!   4. Atlas independently validates the generated artifact.
//!
//! The model never has to write python-docx, ReportLab or python-pptx code.

use crate::document_templates::{instructions_for, template_for};
use crate::tools::python_exec::{ExecutePythonArgs, ExecutePythonTool};
use crate::tools::remember::StringError;
use rig::tool::{Tool, ToolContext};
use serde::{de::Error as _, Deserialize, Serialize};
use serde_json::json;
use std::path::PathBuf;

const BUILDER: &str = include_str!("document_builder.py");
const MIN_CONTENT_CHARS: usize = 20;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentSpec {
    pub title: String,
    #[serde(default)]
    pub subtitle: Option<String>,
    pub sections: Vec<DocumentSection>,
    #[serde(default)]
    pub sources: Vec<DocumentSource>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentSection {
    pub heading: String,
    pub blocks: Vec<DocumentBlock>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum DocumentBlock {
    Paragraph { text: String },
    BulletList { items: Vec<String> },
    NumberedList { items: Vec<String> },
    Quote { text: String },
    Table { headers: Vec<String>, rows: Vec<Vec<String>> },
    Divider,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentSource {
    pub label: String,
    pub title: String,
    pub url: String,
}

impl DocumentSpec {
    pub fn validate(&self) -> Result<(), String> {
        if self.title.trim().len() < 2 || self.title.chars().count() > 160 {
            return Err("document title must contain 2–160 characters".into());
        }
        if self.sections.is_empty() || self.sections.len() > 40 {
            return Err("document must contain between 1 and 40 sections".into());
        }
        if self.subtitle.as_ref().is_some_and(|s| s.chars().count() > 500) {
            return Err("document subtitle may contain at most 500 characters".into());
        }
        let mut total_chars = self.title.chars().count()
            + self.subtitle.as_ref().map(|s| s.chars().count()).unwrap_or(0);
        for (si, section) in self.sections.iter().enumerate() {
            if section.heading.trim().is_empty() || section.heading.chars().count() > 160 {
                return Err(format!("section {} has an invalid heading", si + 1));
            }
            if section.blocks.is_empty() || section.blocks.len() > 60 {
                return Err(format!("section '{}' must contain 1–60 content blocks", section.heading));
            }
            for block in &section.blocks {
                match block {
                    DocumentBlock::Paragraph { text } | DocumentBlock::Quote { text } => {
                        if text.trim().is_empty() { return Err(format!("section '{}' contains an empty text block", section.heading)); }
                        total_chars += text.chars().count();
                    }
                    DocumentBlock::BulletList { items } | DocumentBlock::NumberedList { items } => {
                        if items.is_empty() || items.len() > 60 || items.iter().any(|x| x.trim().is_empty()) {
                            return Err(format!("section '{}' contains an invalid list", section.heading));
                        }
                        total_chars += items.iter().map(|x| x.chars().count()).sum::<usize>();
                    }
                    DocumentBlock::Table { headers, rows } => {
                        if headers.is_empty() || headers.len() > 10 || headers.iter().any(|h| h.trim().is_empty())
                            || rows.is_empty() || rows.len() > 100
                            || rows.iter().any(|r| r.len() != headers.len() || r.iter().all(|c| c.trim().is_empty())) {
                            return Err(format!("section '{}' contains an invalid table", section.heading));
                        }
                        total_chars += headers.iter().map(|x| x.chars().count()).sum::<usize>();
                        total_chars += rows.iter().flatten().map(|x| x.chars().count()).sum::<usize>();
                    }
                    DocumentBlock::Divider => {}
                }
            }
        }
        if total_chars < MIN_CONTENT_CHARS { return Err("document content is too short".into()); }
        if total_chars > 250_000 { return Err("document exceeds the 250,000-character safety limit".into()); }
        if self.sources.len() > 50 { return Err("document may contain at most 50 sources".into()); }
        total_chars += self.sources.iter().map(|source| source.label.chars().count() + source.title.chars().count() + source.url.chars().count()).sum::<usize>();
        if total_chars > 250_000 { return Err("document exceeds the 250,000-character safety limit".into()); }
        for source in &self.sources {
            if source.label.trim().is_empty() || source.title.trim().is_empty()
                || source.label.chars().count() > 32 || source.title.chars().count() > 300 || source.url.chars().count() > 2048
                || !(source.url.starts_with("https://") || source.url.starts_with("http://")) {
                return Err("each source needs a label, title and HTTP(S) URL".into());
            }
        }
        Ok(())
    }
}


pub fn slug(title: &str) -> String {
    let s: String = title
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let s = s.split('_').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("_");
    let s: String = s.chars().take(50).collect();
    if s.is_empty() { "document".to_string() } else { s }
}

pub fn normalize_format(format: &str) -> Option<&'static str> {
    match format.trim().trim_start_matches('.').to_lowercase().as_str() {
        "docx" | "doc" | "word" => Some("docx"),
        "pdf" => Some("pdf"),
        "pptx" | "ppt" | "powerpoint" | "slides" | "presentation" => Some("pptx"),
        _ => None,
    }
}

/// Where the finished file goes: `~/Documents/<name>`. A supplied name is reduced to a bare
/// filename and never overwrites an existing file.
pub fn output_path(title: &str, ext: &str, filename: Option<&str>) -> PathBuf {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| ".".to_string());
    let dir = PathBuf::from(home).join("Documents");
    let stamp = chrono::Local::now().format("%Y%m%d_%H%M%S").to_string();

    if let Some(name) = filename.map(str::trim).filter(|n| !n.is_empty()) {
        let bare = name.rsplit(['/', '\\']).next().unwrap_or(name);
        let stem = bare.rsplit_once('.').map(|(s, _)| s).unwrap_or(bare);
        let stem = slug(stem);
        return unique_output_path(dir.join(format!("{stem}.{ext}")));
    }
    unique_output_path(dir.join(format!("{}_{stamp}.{ext}", slug(title))))
}

fn unique_output_path(candidate: PathBuf) -> PathBuf {
    if !candidate.exists() { return candidate; }
    let parent = candidate.parent().unwrap_or_else(|| std::path::Path::new("."));
    let stem = candidate.file_stem().and_then(|s| s.to_str()).unwrap_or("document");
    let ext = candidate.extension().and_then(|e| e.to_str()).unwrap_or("bin");
    for n in 1usize..=9999 {
        let p = parent.join(format!("{stem}_{n}.{ext}"));
        if !p.exists() { return p; }
    }
    parent.join(format!("{stem}_{}.{}", chrono::Local::now().timestamp_nanos_opt().unwrap_or_default(), ext))
}

fn builder_code(spec_path: &PathBuf, out_path: &PathBuf, format: &str, title: &str) -> String {
    let literal = |s: &str| serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string());
    BUILDER
        .replace("__SPEC_PATH__", &literal(&spec_path.to_string_lossy()))
        .replace("__OUT_PATH__", &literal(&out_path.to_string_lossy()))
        .replace("__FMT__", &literal(format))
        .replace("__TITLE__", &literal(title))
}

fn builder_succeeded(output: &str) -> bool {
    output.lines().any(|line| line.trim() == "Exit Code: 0")
}

pub struct BuiltDocument {
    pub path: PathBuf,
    /// Builder output; includes the file-card marker when the renderer reports a generated file.
    pub tool_output: String,
}

/// Render a validated structured document. JSON is the only model-to-renderer contract.
pub async fn build_document_spec(
    spec: &DocumentSpec,
    format: &str,
    filename: Option<&str>,
) -> Result<BuiltDocument, String> {
    spec.validate()?;
    let ext = normalize_format(format).ok_or_else(|| format!("unsupported format `{format}` (use docx, pdf or pptx)"))?;
    let path = output_path(&spec.title, ext, filename);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("could not create Documents folder: {e}"))?;
    }
    let spec_path = std::env::temp_dir().join(format!("atlas_doc_{}_{}.json", std::process::id(), chrono::Local::now().timestamp_nanos_opt().unwrap_or_default()));
    let serialized = serde_json::to_vec_pretty(spec).map_err(|e| format!("could not serialize document specification: {e}"))?;
    std::fs::write(&spec_path, serialized).map_err(|e| format!("could not write document specification: {e}"))?;
    let code = builder_code(&spec_path, &path, ext, &spec.title);
    let run = ExecutePythonTool.run(ExecutePythonArgs { code, cwd: None }).await;
    let output = run.unwrap_or_else(|e| format!("Error: {e}"));
    let _ = std::fs::remove_file(&spec_path);
    if !builder_succeeded(&output) {
        let _ = std::fs::remove_file(&path);
        let tail: String = output.chars().rev().take(1200).collect::<Vec<_>>().into_iter().rev().collect();
        return Err(format!("the {ext} builder failed. Builder output: {tail}"));
    }
    if !path.is_file() || std::fs::metadata(&path).map(|m| m.len() == 0).unwrap_or(true) {
        return Err(format!("the {ext} builder reported success but no non-empty file exists"));
    }
    // Independent package-level check after Python's own content and format validation.
    match ext {
        "docx" | "pptx" => {
            let file = std::fs::File::open(&path).map_err(|e| e.to_string())?;
            let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("generated {ext} is not a valid OOXML package: {e}"))?;
            if zip.len() == 0 { return Err(format!("generated {ext} package is empty")); }
            zip.by_name(if ext == "docx" { "word/document.xml" } else { "ppt/presentation.xml" })
                .map_err(|e| format!("generated {ext} is missing its core document part: {e}"))?;
        }
        "pdf" => {
            let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
            if !bytes.starts_with(b"%PDF-") || !bytes.windows(5).any(|w| w == b"%%EOF") {
                return Err("generated PDF failed header/EOF validation".into());
            }
        }
        _ => {}
    }
    Ok(BuiltDocument { path, tool_output: output })
}

// The legacy Markdown builder has intentionally been removed; model-facing document
// creation is JSON-only through `build_document_spec` and `CreateDocumentTool`.

// ---------------------------------------------------------------------------------------------
// Template tool
// ---------------------------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct GetDocumentTemplateArgs {
    #[serde(alias = "type", alias = "file_type")]
    pub format: String,
}

pub struct GetDocumentTemplateTool;

impl Tool for GetDocumentTemplateTool {
    const NAME: &'static str = "get_document_template";
    type Error = StringError;
    type Args = GetDocumentTemplateArgs;
    type Output = String;

    async fn call(
        &self,
        _context: &mut ToolContext,
        args: Self::Args,
    ) -> Result<Self::Output, Self::Error> {
        let format = normalize_format(&args.format).ok_or_else(|| StringError(format!(
            "unsupported format `{}` (use docx, pdf or pptx)", args.format
        )))?;
        let instructions = instructions_for(format).unwrap_or("");
        // Keep the template response in the same typed JSON contract as create_document.
        let example: serde_json::Value = serde_json::from_str(template_for(format).unwrap_or("{}"))
            .map_err(|e| StringError(format!("invalid built-in JSON template: {e}")))?;
        Ok(json!({
            "format": format,
            "format_instructions": instructions,
            "document_spec_example": example,
            "allowed_block_types": ["paragraph", "bullet_list", "numbered_list", "quote", "table", "divider"],
            "contract": "Send this document_spec shape as the document argument to create_document. Do not send Markdown or Python."
        }).to_string())
    }

    fn description(&self) -> String {
        "Returns formatting guidance for a DOCX, PDF or PPTX. The model-facing document contract is a structured JSON object passed to create_document; never provide Markdown or Python as the document payload.".to_string()
    }

    fn parameters(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "format": {
                    "type": "string",
                    "enum": ["docx", "pdf", "pptx"],
                    "description": "Requested rich document format."
                }
            },
            "required": ["format"]
        })
    }
}

// ---------------------------------------------------------------------------------------------
// Agent document tool
// ---------------------------------------------------------------------------------------------

/// Small local models sometimes JSON-encode the nested DocumentSpec as a string, omit the
/// discriminator on list blocks, or add `text: null` to a divider. Normalize those harmless
/// shape variations at the tool boundary, then deserialize into the same strict typed model and
/// run the full content validator. Invalid content is still rejected; only unambiguous shape
/// repairs are applied.
fn deserialize_document_spec<'de, D>(deserializer: D) -> Result<DocumentSpec, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = serde_json::Value::deserialize(deserializer)?;
    let mut value = match raw {
        serde_json::Value::String(encoded) => serde_json::from_str::<serde_json::Value>(&encoded)
            .map_err(D::Error::custom)?,
        value => value,
    };
    normalize_document_spec_value(&mut value).map_err(D::Error::custom)?;
    serde_json::from_value(value).map_err(D::Error::custom)
}

fn normalize_document_spec_value(value: &mut serde_json::Value) -> Result<(), String> {
    use serde_json::{Map, Value};

    let root = value
        .as_object_mut()
        .ok_or_else(|| "document must be a JSON object (or a JSON-encoded object string)".to_string())?;
    let sections = root
        .get_mut("sections")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "document.sections must be an array".to_string())?;

    for (section_index, section) in sections.iter_mut().enumerate() {
        let blocks = section
            .as_object_mut()
            .and_then(|section| section.get_mut("blocks"))
            .and_then(Value::as_array_mut)
            .ok_or_else(|| format!("document.sections[{section_index}].blocks must be an array"))?;

        for (block_index, block) in blocks.iter_mut().enumerate() {
            let object = block.as_object_mut().ok_or_else(|| {
                format!("document.sections[{section_index}].blocks[{block_index}] must be an object")
            })?;

            let declared_type = object
                .get("type")
                .and_then(Value::as_str)
                .map(|kind| kind.trim().to_ascii_lowercase().replace('-', "_"));

            let inferred_type = match declared_type.as_deref() {
                Some(kind @ ("paragraph" | "quote" | "bullet_list" | "numbered_list" | "table" | "divider")) => {
                    kind.to_string()
                }
                Some("bullet" | "bullets" | "list") => "bullet_list".to_string(),
                Some("numbered" | "number_list") => "numbered_list".to_string(),
                Some(_) | None => {
                    if object.get("headers").is_some() && object.get("rows").is_some() {
                        "table".to_string()
                    } else if object.get("items").and_then(Value::as_array).is_some() {
                        "bullet_list".to_string()
                    } else if object.get("text").is_some_and(Value::is_null) {
                        "divider".to_string()
                    } else if object.get("text").and_then(Value::as_str).is_some() {
                        "paragraph".to_string()
                    } else {
                        return Err(format!(
                            "document.sections[{section_index}].blocks[{block_index}] is missing a recognizable block type"
                        ));
                    }
                }
            };

            object.insert("type".to_string(), Value::String(inferred_type.clone()));
            if inferred_type == "divider" {
                // The typed Divider variant has no payload. Models occasionally add text:null.
                let mut normalized = Map::new();
                normalized.insert("type".to_string(), Value::String("divider".to_string()));
                *object = normalized;
            }
        }
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateDocumentArgs {
    /// Optional compatibility field. `document.title` is the canonical rendered title.
    #[serde(default)]
    pub title: Option<String>,
    #[serde(alias = "type", alias = "file_type")]
    pub format: String,
    #[serde(deserialize_with = "deserialize_document_spec")]
    pub document: DocumentSpec,
    #[serde(default)]
    pub filename: Option<String>,
}

pub struct CreateDocumentTool;

impl CreateDocumentTool {
    pub async fn run(&self, args: CreateDocumentArgs) -> Result<String, StringError> {
        // `document.title` is authoritative. Small models often make the outer compatibility
        // title slightly different; rejecting an otherwise complete document serves no purpose.
        let doc = build_document_spec(&args.document, &args.format, args.filename.as_deref()).await
            .map_err(StringError)?;
        Ok(format!("Created: {}\n{}", doc.path.to_string_lossy(), doc.tool_output))
    }
}

impl Tool for CreateDocumentTool {
    const NAME: &'static str = "create_document";
    type Error = StringError;
    type Args = CreateDocumentArgs;
    type Output = String;

    async fn call(&self, _context: &mut ToolContext, args: Self::Args) -> Result<Self::Output, Self::Error> {
        self.run(args).await
    }

    fn description(&self) -> String {
        "Creates a DOCX, PDF or PPTX from a structured JSON DocumentSpec. Provide format and a document object (not an encoded JSON string); document.title is authoritative. Each block should include type: paragraph, bullet_list, numbered_list, quote, table or divider. Do not provide Markdown or Python. The renderer validates every section and block before saving.".to_string()
    }

    fn parameters(&self) -> serde_json::Value {
        // Keep this schema deliberately flat. Several local Ollama models do not reliably
        // follow nested `oneOf`/`const` schemas; the deserializer below safely infers a missing
        // block discriminator from the unambiguous payload shape and still validates the result.
        json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "title": {
                    "type": "string",
                    "description": "Optional compatibility title. document.title is the rendered title."
                },
                "format": {"type": "string", "enum": ["docx", "pdf", "pptx"]},
                "filename": {"type": "string"},
                "document": {
                    "type": "object",
                    "additionalProperties": false,
                    "description": "Pass this as a JSON object, not a JSON-encoded string.",
                    "properties": {
                        "title": {"type": "string", "minLength": 2, "maxLength": 160},
                        "subtitle": {"type": "string"},
                        "sections": {
                            "type": "array",
                            "minItems": 1,
                            "maxItems": 40,
                            "items": {
                                "type": "object",
                                "additionalProperties": false,
                                "properties": {
                                    "heading": {"type": "string"},
                                    "blocks": {
                                        "type": "array",
                                        "minItems": 1,
                                        "maxItems": 60,
                                        "items": {
                                            "type": "object",
                                            "additionalProperties": false,
                                            "properties": {
                                                "type": {"type": "string", "enum": ["paragraph", "bullet_list", "numbered_list", "quote", "table", "divider"]},
                                                "text": {"type": "string"},
                                                "items": {"type": "array", "items": {"type": "string"}, "minItems": 1},
                                                "headers": {"type": "array", "items": {"type": "string"}, "minItems": 1},
                                                "rows": {"type": "array", "items": {"type": "array", "items": {"type": "string"}}}
                                            },
                                            "required": ["type"]
                                        }
                                    }
                                },
                                "required": ["heading", "blocks"]
                            }
                        },
                        "sources": {
                            "type": "array",
                            "items": {
                                "type": "object",
                                "additionalProperties": false,
                                "properties": {
                                    "label": {"type": "string"},
                                    "title": {"type": "string"},
                                    "url": {"type": "string"}
                                },
                                "required": ["label", "title", "url"]
                            }
                        }
                    },
                    "required": ["title", "sections"]
                }
            },
            "required": ["format", "document"]
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn document_tool_accepts_json_string_and_infers_omitted_block_types() {
        let spec = json!({
            "title": "A useful example report",
            "sections": [{
                "heading": "Summary",
                "blocks": [
                    {"text": "This is enough content for validation of the report."},
                    {"items": ["One finding", "Another finding"]},
                    {"type": "divider", "text": null}
                ]
            }]
        });
        let encoded = serde_json::to_string(&spec).unwrap();
        let args = json!({
            "title": "Different outer title is tolerated",
            "format": "docx",
            "document": encoded
        });
        let parsed: CreateDocumentArgs = serde_json::from_value(args).unwrap();
        assert_eq!(parsed.document.title, "A useful example report");
        assert_eq!(parsed.document.sections[0].blocks.len(), 3);
        assert!(matches!(&parsed.document.sections[0].blocks[0], DocumentBlock::Paragraph { .. }));
        assert!(matches!(&parsed.document.sections[0].blocks[1], DocumentBlock::BulletList { .. }));
        assert!(matches!(&parsed.document.sections[0].blocks[2], DocumentBlock::Divider));
        parsed.document.validate().unwrap();
    }

    #[test]
    fn document_tool_accepts_object_payload_and_preserves_explicit_block_types() {
        let args = json!({
            "format": "docx",
            "document": {
                "title": "Example report title",
                "sections": [{
                    "heading": "Evidence",
                    "blocks": [
                        {"type": "paragraph", "text": "A sufficiently long paragraph for the document validation test."},
                        {"type": "numbered_list", "items": ["First", "Second"]}
                    ]
                }]
            }
        });
        let parsed: CreateDocumentArgs = serde_json::from_value(args).unwrap();
        assert!(matches!(&parsed.document.sections[0].blocks[1], DocumentBlock::NumberedList { .. }));
        parsed.document.validate().unwrap();
    }

    #[test]
    fn builder_template_has_all_placeholders() {
        for p in ["__SPEC_PATH__", "__OUT_PATH__", "__FMT__", "__TITLE__"] {
            assert!(BUILDER.contains(p));
        }
        assert!(BUILDER.contains("parse_document_spec"));
    }

    #[test]
    fn formats_and_slugs() {
        assert_eq!(normalize_format("DOCX"), Some("docx"));
        assert_eq!(normalize_format(".pdf"), Some("pdf"));
        assert_eq!(normalize_format("PowerPoint"), Some("pptx"));
        assert_eq!(normalize_format("xlsx"), None);
        assert_eq!(slug("BRICS Summit 2026: Executive Report!"), "brics_summit_2026_executive_report");
        assert_eq!(slug("???"), "document");
    }

    #[test]
    fn document_spec_rejects_unknown_fields_and_malformed_tables() {
        let unknown = json!({
            "title": "Example report", "sections": [{"heading": "Overview", "extra": true,
            "blocks": [{"type": "paragraph", "text": "Some substantive content here."}]}]
        });
        assert!(serde_json::from_value::<DocumentSpec>(unknown).is_err());

        let malformed = DocumentSpec {
            title: "Example report".into(), subtitle: None,
            sections: vec![DocumentSection { heading: "Overview".into(), blocks: vec![
                DocumentBlock::Table { headers: vec!["Name".into(), "Value".into()], rows: vec![vec!["Only one".into()]] }
            ] }], sources: vec![],
        };
        assert!(malformed.validate().is_err());
    }

    #[test]
    fn builder_exit_status_is_required_for_success() {
        assert!(builder_succeeded("Exit Code: 0\n--- STDOUT ---\nCreated: /tmp/a.pptx"));
        assert!(!builder_succeeded("Exit Code: 1\n--- STDERR ---\nTraceback"));
        assert!(!builder_succeeded("Error: blocked"));
    }

    #[test]
    fn templates_are_present_and_format_specific() {
        let docx = template_for("docx").unwrap();
        let pdf = template_for("pdf").unwrap();
        let pptx = template_for("pptx").unwrap();
        for template in [docx, pdf, pptx] {
            let value: serde_json::Value = serde_json::from_str(template).unwrap();
            assert!(value.get("title").and_then(|v| v.as_str()).is_some());
            assert!(value.get("sections").and_then(|v| v.as_array()).is_some());
            assert!(!template.contains("## Overview"));
        }
        assert!(instructions_for("pptx").unwrap().contains("each section as a slide"));
    }

    #[test]
    fn user_filenames_cannot_escape_documents() {
        let p = output_path("T", "docx", Some("../../etc/passwd.docx"));
        assert_eq!(p.parent().unwrap().file_name().unwrap(), "Documents");
        assert!(p.to_string_lossy().ends_with("passwd.docx") || p.to_string_lossy().contains("passwd_"));
    }
}
