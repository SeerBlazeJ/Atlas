//! Format-specific JSON contracts for document generation.
//!
//! Every template is a valid example of the same versioned-in-practice DocumentSpec shape.
//! Format differences are expressed as guidance; the renderer contract itself stays stable.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentTemplateKind {
    Docx,
    Pdf,
    Pptx,
}

impl DocumentTemplateKind {
    pub fn from_format(format: &str) -> Option<Self> {
        match format.trim().trim_start_matches('.').to_lowercase().as_str() {
            "docx" | "doc" | "word" => Some(Self::Docx),
            "pdf" => Some(Self::Pdf),
            "pptx" | "ppt" | "powerpoint" | "slides" | "presentation" => Some(Self::Pptx),
            _ => None,
        }
    }

    pub fn canonical_format(self) -> &'static str {
        match self {
            Self::Docx => "docx",
            Self::Pdf => "pdf",
            Self::Pptx => "pptx",
        }
    }

    pub fn template(self) -> &'static str {
        match self {
            Self::Docx => include_str!("../prompts/document_templates/docx.json"),
            Self::Pdf => include_str!("../prompts/document_templates/pdf.json"),
            Self::Pptx => include_str!("../prompts/document_templates/pptx.json"),
        }
    }

    pub fn instructions(self) -> &'static str {
        match self {
            Self::Docx => "Return only the DocumentSpec JSON object. Use descriptive sections, substantial paragraphs, and lists where helpful. Tables must be compact and have equal-width rows. Do not include Markdown fences or renderer code.",
            Self::Pdf => "Return only the DocumentSpec JSON object. Use print-friendly section lengths, descriptive headings, compact tables, and concise source entries. Do not include Markdown fences or renderer code.",
            Self::Pptx => "Return only the DocumentSpec JSON object. Treat each section as a slide. Keep each slide focused, use a short heading and normally 3–6 concise bullet items, and avoid dense paragraphs or wide tables. Do not include Markdown fences or renderer code.",
        }
    }
}

pub fn template_for(format: &str) -> Option<&'static str> {
    DocumentTemplateKind::from_format(format).map(DocumentTemplateKind::template)
}

pub fn instructions_for(format: &str) -> Option<&'static str> {
    DocumentTemplateKind::from_format(format).map(DocumentTemplateKind::instructions)
}
