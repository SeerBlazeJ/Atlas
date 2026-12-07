# Atlas deterministic rich-document renderer.
# The SLM supplies a typed JSON specification; this script validates and renders it.
import datetime as _datetime
import json
import os
import re
import zipfile
from xml.sax.saxutils import escape

SPEC_PATH = __SPEC_PATH__
OUT_PATH = __OUT_PATH__
FMT = __FMT__
TITLE = __TITLE__
NL = chr(10)


def strip_comments(text):
    return re.sub(r"<!--.*?-->", "", text, flags=re.S)


def inline_parts(text):
    """Return (text, bold, italic, code, href) runs from modest Markdown inline syntax."""
    text = text.strip()
    pattern = re.compile(r"(\*\*[^*]+\*\*|__[^_]+__|\*[^*]+\*|_[^_]+_|`[^`]+`|\[[^\]]+\]\([^\)]+\))")
    out = []
    pos = 0
    for m in pattern.finditer(text):
        if m.start() > pos:
            out.append((text[pos:m.start()], False, False, False, None))
        token = m.group(0)
        bold = token.startswith("**") or token.startswith("__")
        italic = (token.startswith("*") and not bold) or (token.startswith("_") and not bold)
        code = token.startswith("`")
        href = None
        value = token
        if token.startswith("["):
            lm = re.match(r"\[([^\]]+)\]\(([^\)]+)\)", token)
            if lm:
                value, href = lm.group(1), lm.group(2)
        elif bold or italic or code:
            value = token[2:-2] if bold else token[1:-1]
        out.append((value, bold, italic, code, href))
        pos = m.end()
    if pos < len(text):
        out.append((text[pos:], False, False, False, None))
    return out or [("", False, False, False, None)]


def plain(text):
    return "".join(p[0] for p in inline_parts(text))


def rich_html(text):
    parts = []
    for value, bold, italic, code, href in inline_parts(text):
        escaped = escape(value)
        if code:
            escaped = "<font name=Courier>" + escaped + "</font>"
        if italic:
            escaped = "<i>" + escaped + "</i>"
        if bold:
            escaped = "<b>" + escaped + "</b>"
        if href:
            escaped = '<link href="%s" color="#2F67D8">%s</link>' % (escape(href, {"\"": "&quot;"}), escaped)
        parts.append(escaped)
    return "".join(parts)


def is_table_separator_row(cells):
    return bool(cells) and all(re.fullmatch(r":?-{2,}:?", c.strip()) for c in cells)


def parse_markdown(raw):
    raw = strip_comments(raw).replace(chr(13), "")
    lines = raw.splitlines()
    # Small models sometimes wrap their final Markdown in a ```markdown fence. Accept it so the
    # fixed renderer, rather than the SLM, decides how the content is interpreted.
    if len(lines) >= 2 and lines[0].strip().startswith("```") and lines[-1].strip() == "```":
        lines = lines[1:-1]
    blocks = []
    i = 0
    in_frontmatter = bool(lines and lines[0].strip() == "---")
    if in_frontmatter:
        i = 1
        while i < len(lines) and lines[i].strip() != "---":
            i += 1
        i += 1

    para = []

    def flush_para():
        nonlocal para
        if para:
            value = " ".join(x.strip() for x in para).strip()
            if value:
                blocks.append({"type": "para", "text": value})
            para = []

    while i < len(lines):
        raw_line = lines[i]
        s = raw_line.strip()
        if not s:
            flush_para()
            i += 1
            continue
        if re.match(r"^\s*[-*_](\s*[-*_]){2,}\s*$", s):
            flush_para()
            blocks.append({"type": "hr"})
            i += 1
            continue
        hm = re.match(r"^(#{1,3})\s+(.+?)\s*$", s)
        if hm:
            flush_para()
            blocks.append({"type": "heading", "level": len(hm.group(1)), "text": hm.group(2).strip()})
            i += 1
            continue
        if s.startswith(">"):
            flush_para()
            quote = re.sub(r"^>\s?", "", s)
            blocks.append({"type": "quote", "text": quote})
            i += 1
            continue
        if s.startswith("!"):
            im = re.match(r"!\[([^\]]*)\]\(([^\)]+)\)", s)
            if im:
                flush_para()
                blocks.append({"type": "image", "alt": im.group(1), "path": im.group(2)})
                i += 1
                continue
        if s.startswith("|") and s.count("|") >= 2:
            flush_para()
            rows = []
            while i < len(lines) and lines[i].strip().startswith("|") and lines[i].strip().count("|") >= 2:
                cells = [c.strip() for c in lines[i].strip().strip("|").split("|")]
                if not is_table_separator_row(cells):
                    rows.append(cells)
                i += 1
            if rows:
                blocks.append({"type": "table", "rows": rows})
            continue
        bm = re.match(r"^\s*[-*\u2022]\s+(.+)$", raw_line)
        if bm:
            flush_para()
            items = []
            while i < len(lines):
                mm = re.match(r"^\s*[-*\u2022]\s+(.+)$", lines[i])
                if not mm:
                    break
                items.append(mm.group(1).strip())
                i += 1
            blocks.append({"type": "bullet", "items": items})
            continue
        nm = re.match(r"^\s*\d+[.)]\s+(.+)$", raw_line)
        if nm:
            flush_para()
            items = []
            while i < len(lines):
                mm = re.match(r"^\s*\d+[.)]\s+(.+)$", lines[i])
                if not mm:
                    break
                items.append(mm.group(1).strip())
                i += 1
            blocks.append({"type": "number", "items": items})
            continue
        para.append(s)
        i += 1
    flush_para()
    return blocks


def parse_document_spec(path):
    """Strictly validate the model-authored JSON contract and map it to renderer blocks."""
    with open(path, "r", encoding="utf-8") as fh:
        spec = json.load(fh)
    if not isinstance(spec, dict) or set(spec) - {"title", "subtitle", "sections", "sources"} or "title" not in spec or "sections" not in spec:
        raise SystemExit("Document validation failed: invalid top-level object or unknown/missing properties")
    if spec.get("subtitle") is not None and (not isinstance(spec["subtitle"], str) or len(spec["subtitle"]) > 500):
        raise SystemExit("Document validation failed: subtitle must be text of at most 500 characters")
    if not isinstance(spec.get("title"), str) or not (2 <= len(spec["title"].strip()) <= 160):
        raise SystemExit("Document validation failed: title must contain 2–160 characters")
    sections = spec.get("sections")
    if not isinstance(sections, list) or not (1 <= len(sections) <= 40):
        raise SystemExit("Document validation failed: sections must contain 1–40 entries")
    blocks = [{"type": "heading", "level": 1, "text": spec["title"]}]
    if spec.get("subtitle"):
        if not isinstance(spec["subtitle"], str):
            raise SystemExit("Document validation failed: subtitle must be text")
        blocks.append({"type": "para", "text": spec["subtitle"]})
    allowed = {
        "paragraph": {"type", "text"}, "quote": {"type", "text"},
        "bullet_list": {"type", "items"}, "numbered_list": {"type", "items"},
        "table": {"type", "headers", "rows"}, "divider": {"type"}
    }
    for si, section in enumerate(sections, 1):
        if not isinstance(section, dict) or set(section) != {"heading", "blocks"}:
            raise SystemExit("Document validation failed: section %d has invalid properties" % si)
        heading, content = section["heading"], section["blocks"]
        if not isinstance(heading, str) or not heading.strip() or len(heading) > 160:
            raise SystemExit("Document validation failed: section %d has invalid heading" % si)
        if not isinstance(content, list) or not (1 <= len(content) <= 60):
            raise SystemExit("Document validation failed: section %s needs 1–60 blocks" % heading)
        blocks.append({"type": "heading", "level": 2, "text": heading})
        for bi, block in enumerate(content, 1):
            if not isinstance(block, dict) or block.get("type") not in allowed or set(block) != allowed[block.get("type")]:
                raise SystemExit("Document validation failed: block %d in section %s has unknown or missing properties" % (bi, heading))
            typ = block["type"]
            if typ in ("paragraph", "quote"):
                value = block.get("text")
                if not isinstance(value, str) or not value.strip():
                    raise SystemExit("Document validation failed: empty %s block" % typ)
                blocks.append({"type": "para" if typ == "paragraph" else "quote", "text": value})
            elif typ in ("bullet_list", "numbered_list"):
                items = block.get("items")
                if not isinstance(items, list) or not (1 <= len(items) <= 60) or any(not isinstance(x, str) or not x.strip() for x in items):
                    raise SystemExit("Document validation failed: invalid list block")
                blocks.append({"type": "bullet" if typ == "bullet_list" else "number", "items": items})
            elif typ == "table":
                headers, rows = block.get("headers"), block.get("rows")
                if not isinstance(headers, list) or not (1 <= len(headers) <= 10) or not isinstance(rows, list) or not (1 <= len(rows) <= 100):
                    raise SystemExit("Document validation failed: invalid table dimensions")
                if any(not isinstance(x, str) or not x.strip() for x in headers) or any(not isinstance(r, list) or len(r) != len(headers) or any(not isinstance(x, str) for x in r) for r in rows):
                    raise SystemExit("Document validation failed: table rows must match non-empty header width and contain strings")
                blocks.append({"type": "table", "rows": [headers] + rows})
            else:
                blocks.append({"type": "hr"})
    sources = spec.get("sources", [])
    if not isinstance(sources, list) or len(sources) > 50:
        raise SystemExit("Document validation failed: sources must be a list of at most 50")
    if sources:
        blocks.append({"type": "heading", "level": 2, "text": "Sources"})
        for source in sources:
            if not isinstance(source, dict) or set(source) != {"label", "title", "url"}:
                raise SystemExit("Document validation failed: invalid source object")
            if not all(isinstance(source[k], str) and source[k].strip() for k in ("label", "title", "url")) or not source["url"].startswith(("https://", "http://")):
                raise SystemExit("Document validation failed: source requires label, title and HTTP(S) URL")
            blocks.append({"type": "para", "text": "%s — %s (%s)" % (source["label"], source["title"], source["url"])})
    total_chars = sum(len(str(b.get("text", ""))) + sum(len(x) for x in b.get("items", [])) + sum(len(x) for row in b.get("rows", []) for x in row) for b in blocks)
    if total_chars < 20 or total_chars > 250000:
        raise SystemExit("Document validation failed: total document text must be 20–250000 characters")
    return blocks


def content_blocks(blocks):
    return [b for b in blocks if not (b["type"] == "heading" and b["level"] == 1 and plain(b["text"]).strip().lower() == TITLE.strip().lower())]


def safe_image_path(path):
    candidate = path.strip().strip('"\'')
    if os.path.isfile(candidate):
        return candidate
    return None


def add_docx_hyperlink(paragraph, text, url):
    from docx.oxml import OxmlElement
    from docx.oxml.ns import qn

    part = paragraph.part
    relationship = part.relate_to(url, "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink", is_external=True)
    hyperlink = OxmlElement("w:hyperlink")
    hyperlink.set(qn("r:id"), relationship)
    run = OxmlElement("w:r")
    rpr = OxmlElement("w:rPr")
    color = OxmlElement("w:color")
    color.set(qn("w:val"), "2F67D8")
    rpr.append(color)
    underline = OxmlElement("w:u")
    underline.set(qn("w:val"), "single")
    rpr.append(underline)
    run.append(rpr)
    text_node = OxmlElement("w:t")
    text_node.text = text
    run.append(text_node)
    hyperlink.append(run)
    paragraph._p.append(hyperlink)


def add_docx_runs(paragraph, text):
    from docx.shared import Pt
    for value, bold, italic, code, href in inline_parts(text):
        if href:
            add_docx_hyperlink(paragraph, value, href)
            continue
        run = paragraph.add_run(value)
        run.bold = bold
        run.italic = italic
        if code:
            run.font.name = "Courier New"
            run.font.size = Pt(9)


def set_cell_shading(cell, fill):
    from docx.oxml import OxmlElement
    from docx.oxml.ns import qn
    tc_pr = cell._tc.get_or_add_tcPr()
    shd = tc_pr.find(qn("w:shd"))
    if shd is None:
        shd = OxmlElement("w:shd")
        tc_pr.append(shd)
    shd.set(qn("w:fill"), fill)


def set_cell_margins(cell, top=90, start=100, bottom=90, end=100):
    from docx.oxml import OxmlElement
    from docx.oxml.ns import qn
    tc = cell._tc
    tc_pr = tc.get_or_add_tcPr()
    tc_mar = tc_pr.first_child_found_in("w:tcMar")
    if tc_mar is None:
        tc_mar = OxmlElement("w:tcMar")
        tc_pr.append(tc_mar)
    for m, value in (("top", top), ("start", start), ("bottom", bottom), ("end", end)):
        node = tc_mar.find(qn("w:" + m))
        if node is None:
            node = OxmlElement("w:" + m)
            tc_mar.append(node)
        node.set(qn("w:w"), str(value))
        node.set(qn("w:type"), "dxa")


def add_page_number(paragraph):
    from docx.oxml import OxmlElement
    from docx.oxml.ns import qn
    run = paragraph.add_run()
    fld_char1 = OxmlElement("w:fldChar")
    fld_char1.set(qn("w:fldCharType"), "begin")
    instr = OxmlElement("w:instrText")
    instr.set(qn("xml:space"), "preserve")
    instr.text = " PAGE "
    fld_char2 = OxmlElement("w:fldChar")
    fld_char2.set(qn("w:fldCharType"), "end")
    run._r.append(fld_char1)
    run._r.append(instr)
    run._r.append(fld_char2)


def render_docx(blocks):
    from docx import Document
    from docx.enum.section import WD_SECTION
    from docx.enum.text import WD_ALIGN_PARAGRAPH
    from docx.shared import Inches, Pt

    doc = Document()
    section = doc.sections[0]
    section.top_margin = Inches(0.72)
    section.bottom_margin = Inches(0.72)
    section.left_margin = Inches(0.78)
    section.right_margin = Inches(0.78)

    styles = doc.styles
    styles["Normal"].font.name = "Aptos"
    styles["Normal"].font.size = Pt(10.5)
    styles["Normal"].paragraph_format.space_after = Pt(6)
    styles["Normal"].paragraph_format.line_spacing = 1.08
    for name, size in (("Title", 28), ("Heading 1", 19), ("Heading 2", 15), ("Heading 3", 12)):
        styles[name].font.name = "Aptos Display" if name != "Normal" else "Aptos"
        styles[name].font.size = Pt(size)
        styles[name].font.bold = True

    footer = section.footer.paragraphs[0]
    footer.alignment = WD_ALIGN_PARAGRAPH.CENTER
    r = footer.add_run("Atlas  •  ")
    r.font.size = Pt(8)
    add_page_number(footer)

    title = doc.add_paragraph()
    title.alignment = WD_ALIGN_PARAGRAPH.CENTER
    title.paragraph_format.space_after = Pt(8)
    rr = title.add_run(TITLE)
    rr.bold = True
    rr.font.name = "Aptos Display"
    rr.font.size = Pt(28)

    subtitle = doc.add_paragraph()
    subtitle.alignment = WD_ALIGN_PARAGRAPH.CENTER
    sr = subtitle.add_run("Prepared by Atlas  •  " + _datetime.date.today().isoformat())
    sr.font.size = Pt(9)

    intro = doc.add_paragraph()
    intro.alignment = WD_ALIGN_PARAGRAPH.CENTER
    ir = intro.add_run("Professional document generated from a validated JSON specification.")
    ir.italic = True
    ir.font.size = Pt(9)

    doc.add_page_break()

    for b in content_blocks(blocks):
        typ = b["type"]
        if typ == "heading":
            level = min(3, max(1, b["level"]))
            p = doc.add_heading(plain(b["text"]), level=level)
            p.paragraph_format.keep_with_next = True
        elif typ == "para":
            p = doc.add_paragraph()
            add_docx_runs(p, b["text"])
        elif typ in ("bullet", "number"):
            style = "List Bullet" if typ == "bullet" else "List Number"
            for item in b["items"]:
                p = doc.add_paragraph(style=style)
                add_docx_runs(p, item)
                p.paragraph_format.space_after = Pt(2)
        elif typ == "quote":
            p = doc.add_paragraph()
            p.paragraph_format.left_indent = Inches(0.28)
            p.paragraph_format.right_indent = Inches(0.18)
            r = p.add_run(plain(b["text"]))
            r.italic = True
        elif typ == "table":
            rows = b["rows"]
            width = max(len(r) for r in rows)
            table = doc.add_table(rows=len(rows), cols=width)
            table.style = "Table Grid"
            table.autofit = True
            for ri, row in enumerate(rows):
                for ci in range(width):
                    cell = table.cell(ri, ci)
                    set_cell_margins(cell)
                    cell.text = ""
                    p = cell.paragraphs[0]
                    add_docx_runs(p, row[ci] if ci < len(row) else "")
                    if ri == 0:
                        set_cell_shading(cell, "EAF0F8")
                        for run in p.runs:
                            run.bold = True
            for cell in table.rows[0].cells:
                for p in cell.paragraphs:
                    p.paragraph_format.keep_with_next = True
            doc.add_paragraph().paragraph_format.space_after = Pt(3)
        elif typ == "image":
            path = safe_image_path(b["path"])
            if path:
                try:
                    p = doc.add_paragraph()
                    p.alignment = WD_ALIGN_PARAGRAPH.CENTER
                    p.add_run().add_picture(path, width=Inches(5.9))
                    if b["alt"]:
                        cap = doc.add_paragraph(b["alt"])
                        cap.alignment = WD_ALIGN_PARAGRAPH.CENTER
                except Exception:
                    pass
        elif typ == "hr":
            p = doc.add_paragraph()
            p.paragraph_format.space_after = Pt(4)
            r = p.add_run("────────────────────────────────────────")
            r.font.color.rgb = __import__("docx").shared.RGBColor(190, 198, 210)

    doc.save(OUT_PATH)
    with zipfile.ZipFile(OUT_PATH) as zf:
        bad = zf.testzip()
        if bad:
            raise SystemExit("DOCX validation failed: corrupt package entry " + bad)


def render_pdf(blocks):
    from reportlab.lib import colors
    from reportlab.lib.enums import TA_CENTER, TA_LEFT
    from reportlab.lib.pagesizes import A4
    from reportlab.lib.styles import ParagraphStyle, getSampleStyleSheet
    from reportlab.lib.units import mm
    from reportlab.platypus import (
        Image,
        KeepTogether,
        ListFlowable,
        ListItem,
        PageBreak,
        Paragraph,
        SimpleDocTemplate,
        Spacer,
        Table,
        TableStyle,
    )

    styles = getSampleStyleSheet()
    title_style = ParagraphStyle("AtlasTitle", parent=styles["Title"], fontName="Helvetica-Bold", fontSize=25, leading=30, alignment=TA_CENTER, spaceAfter=8, textColor=colors.HexColor("#172033"))
    meta_style = ParagraphStyle("AtlasMeta", parent=styles["Normal"], fontSize=8.5, leading=11, alignment=TA_CENTER, textColor=colors.HexColor("#657086"), spaceAfter=8)
    h1 = ParagraphStyle("AtlasH1", parent=styles["Heading1"], fontName="Helvetica-Bold", fontSize=18, leading=22, textColor=colors.HexColor("#172033"), spaceBefore=11, spaceAfter=6)
    h2 = ParagraphStyle("AtlasH2", parent=styles["Heading2"], fontName="Helvetica-Bold", fontSize=14, leading=18, textColor=colors.HexColor("#2F67D8"), spaceBefore=9, spaceAfter=5)
    h3 = ParagraphStyle("AtlasH3", parent=styles["Heading3"], fontName="Helvetica-Bold", fontSize=11, leading=14, textColor=colors.HexColor("#4B5565"), spaceBefore=6, spaceAfter=3)
    body = ParagraphStyle("AtlasBody", parent=styles["BodyText"], fontName="Helvetica", fontSize=9.6, leading=14, textColor=colors.HexColor("#222B3A"), spaceAfter=6)
    quote = ParagraphStyle("AtlasQuote", parent=body, leftIndent=12, rightIndent=12, textColor=colors.HexColor("#4B5565"), borderPadding=7, backColor=colors.HexColor("#F2F5F9"))
    bullet_style = ParagraphStyle("AtlasBullet", parent=body, leftIndent=12, firstLineIndent=0, spaceAfter=3)
    small = ParagraphStyle("AtlasSmall", parent=body, fontSize=7.8, leading=10, textColor=colors.HexColor("#5F6B7A"))

    def footer(canvas, doc):
        canvas.saveState()
        canvas.setStrokeColor(colors.HexColor("#D8DEE8"))
        canvas.line(18 * mm, 12 * mm, A4[0] - 18 * mm, 12 * mm)
        canvas.setFont("Helvetica", 7.5)
        canvas.setFillColor(colors.HexColor("#697586"))
        canvas.drawString(18 * mm, 7.5 * mm, "Atlas")
        canvas.drawRightString(A4[0] - 18 * mm, 7.5 * mm, "Page %d" % doc.page)
        canvas.restoreState()

    doc = SimpleDocTemplate(
        OUT_PATH,
        pagesize=A4,
        leftMargin=18 * mm,
        rightMargin=18 * mm,
        topMargin=17 * mm,
        bottomMargin=17 * mm,
        title=TITLE,
        author="Atlas",
        subject="Generated document",
    )
    story = [Paragraph(escape(TITLE), title_style), Paragraph("Prepared by Atlas  •  " + _datetime.date.today().isoformat(), meta_style), Spacer(1, 4)]

    table_index = 0
    for b in content_blocks(blocks):
        typ = b["type"]
        if typ == "heading":
            style = h1 if b["level"] == 1 else h2 if b["level"] == 2 else h3
            story.append(Paragraph(rich_html(b["text"]), style))
        elif typ == "para":
            story.append(Paragraph(rich_html(b["text"]), body))
        elif typ in ("bullet", "number"):
            ordered = typ == "number"
            items = [ListItem(Paragraph(rich_html(x), bullet_style), leftIndent=7) for x in b["items"]]
            if ordered:
                story.append(ListFlowable(items, bulletType="1", start="1", leftIndent=16, bulletFontName="Helvetica", bulletFontSize=8.5))
            else:
                story.append(ListFlowable(items, bulletType="bullet", leftIndent=16, bulletFontName="Helvetica", bulletFontSize=8.5))
            story.append(Spacer(1, 3))
        elif typ == "quote":
            story.append(KeepTogether([Paragraph(rich_html(b["text"]), quote), Spacer(1, 4)]))
        elif typ == "table":
            rows = b["rows"]
            width = max(len(r) for r in rows)
            data = []
            for ri, row in enumerate(rows):
                cells = row + [""] * (width - len(row))
                style = small if ri == 0 else body
                data.append([Paragraph(rich_html(c), style) for c in cells])
            t = Table(data, colWidths=[174 * mm / width] * width, repeatRows=1, hAlign="LEFT", splitByRow=1)
            t.setStyle(TableStyle([
                ("GRID", (0, 0), (-1, -1), 0.35, colors.HexColor("#CAD2DE")),
                ("BACKGROUND", (0, 0), (-1, 0), colors.HexColor("#EAF0F8")),
                ("TEXTCOLOR", (0, 0), (-1, 0), colors.HexColor("#172033")),
                ("VALIGN", (0, 0), (-1, -1), "TOP"),
                ("LEFTPADDING", (0, 0), (-1, -1), 6),
                ("RIGHTPADDING", (0, 0), (-1, -1), 6),
                ("TOPPADDING", (0, 0), (-1, -1), 5),
                ("BOTTOMPADDING", (0, 0), (-1, -1), 5),
            ]))
            story.extend([Spacer(1, 3), t, Spacer(1, 7)])
            table_index += 1
        elif typ == "image":
            path = safe_image_path(b["path"])
            if path:
                try:
                    img = Image(path)
                    img._restrictSize(150 * mm, 95 * mm)
                    story.extend([Spacer(1, 4), img, Spacer(1, 3)])
                    if b["alt"]:
                        story.append(Paragraph(escape(b["alt"]), small))
                except Exception:
                    pass
        elif typ == "hr":
            story.append(Spacer(1, 4))
            story.append(Table([[""]], colWidths=[174 * mm], rowHeights=[0.7], style=[("BACKGROUND", (0, 0), (-1, -1), colors.HexColor("#D8DEE8"))]))
            story.append(Spacer(1, 5))

    doc.build(story, onFirstPage=footer, onLaterPages=footer)
    with open(OUT_PATH, "rb") as fh:
        if fh.read(5) != b"%PDF-":
            raise SystemExit("PDF validation failed: output is not a PDF")


def pptx_add_textbox(slide, left, top, width, height, text, font_size=18, bold=False, color="172033", valign=None):
    from pptx.enum.text import MSO_ANCHOR
    from pptx.enum.text import PP_ALIGN
    from pptx.util import Pt

    box = slide.shapes.add_textbox(left, top, width, height)
    tf = box.text_frame
    tf.clear()
    tf.word_wrap = True
    if valign:
        tf.vertical_anchor = valign
    p = tf.paragraphs[0]
    p.alignment = PP_ALIGN.LEFT
    run = p.add_run()
    run.text = plain(text)
    run.font.name = "Aptos"
    run.font.size = Pt(font_size)
    run.font.bold = bold
    from pptx.dml.color import RGBColor
    run.font.color.rgb = RGBColor.from_string(color)
    return box


def pptx_add_rich_paragraph(tf, text, font_size=20, bold=False, color="253046", bullet=False):
    from pptx.util import Pt
    from pptx.dml.color import RGBColor
    from pptx.enum.text import PP_ALIGN
    p = tf.add_paragraph()
    p.alignment = PP_ALIGN.LEFT
    p.space_after = Pt(6)
    if bullet:
        p.text = "• "
        p.level = 0
        run = p.add_run()
        run.text = plain(text)
    else:
        run = p.add_run()
        run.text = plain(text)
    run.font.name = "Aptos"
    run.font.size = Pt(font_size)
    run.font.bold = bold
    run.font.color.rgb = RGBColor.from_string(color)
    return p


def pptx_add_table(slide, rows, left, top, width, height):
    from pptx.dml.color import RGBColor
    from pptx.util import Pt

    cols = max(len(r) for r in rows)
    table_shape = slide.shapes.add_table(len(rows), cols, left, top, width, height)
    table = table_shape.table
    for ci in range(cols):
        table.columns[ci].width = int(width / cols)
    row_h = int(height / len(rows))
    for ri in range(len(rows)):
        table.rows[ri].height = row_h
        for ci in range(cols):
            cell = table.cell(ri, ci)
            cell.text_frame.clear()
            p = cell.text_frame.paragraphs[0]
            r = p.add_run()
            r.text = plain(rows[ri][ci] if ci < len(rows[ri]) else "")
            r.font.name = "Aptos"
            r.font.size = Pt(15 if ri == 0 else 13)
            r.font.bold = ri == 0
            r.font.color.rgb = RGBColor.from_string("172033")
            cell.fill.solid()
            cell.fill.fore_color.rgb = RGBColor.from_string("EAF0F8" if ri == 0 else "FFFFFF")
    return table_shape


def slide_footer(slide, number, width, height):
    from pptx.dml.color import RGBColor
    from pptx.enum.shapes import MSO_SHAPE
    from pptx.util import Pt
    from pptx.enum.text import PP_ALIGN

    line = slide.shapes.add_shape(MSO_SHAPE.RECTANGLE, 0, height - 1, width, 1)
    line.fill.solid()
    line.fill.fore_color.rgb = RGBColor.from_string("DDE3EC")
    line.line.fill.background()
    box = slide.shapes.add_textbox(0, height - 18, width - 18, 12)
    p = box.text_frame.paragraphs[0]
    p.alignment = PP_ALIGN.RIGHT
    r = p.add_run()
    r.text = "Atlas  •  %d" % number
    r.font.name = "Aptos"
    r.font.size = Pt(7.5)
    r.font.color.rgb = RGBColor.from_string("657086")


def render_pptx(blocks):
    from pptx import Presentation
    from pptx.util import Inches, Pt
    from pptx.dml.color import RGBColor
    from pptx.enum.shapes import MSO_SHAPE

    prs = Presentation()
    prs.slide_width = Inches(13.333)
    prs.slide_height = Inches(7.5)
    W, H = prs.slide_width, prs.slide_height

    dark = RGBColor.from_string("172033")
    accent = RGBColor.from_string("2F67D8")
    light = RGBColor.from_string("F6F8FB")
    muted = RGBColor.from_string("657086")
    raw_content = list(blocks)

    # Title slide: always real content, even when the SLM omits a title heading.
    title_slide = prs.slides.add_slide(prs.slide_layouts[6])
    bg = title_slide.background.fill
    bg.solid()
    bg.fore_color.rgb = dark
    band = title_slide.shapes.add_shape(MSO_SHAPE.RECTANGLE, 0, 0, Inches(0.24), H)
    band.fill.solid()
    band.fill.fore_color.rgb = accent
    band.line.fill.background()

    subtitle = None
    title_heading_seen = False
    for b in raw_content:
        if b["type"] == "heading" and b["level"] == 1 and not title_heading_seen:
            title_heading_seen = True
            continue
        if title_heading_seen and b["type"] == "para":
            subtitle = b["text"]
            break
    pptx_add_textbox(title_slide, Inches(0.85), Inches(2.05), Inches(11.6), Inches(1.25), TITLE, font_size=31, bold=True, color="FFFFFF")
    if subtitle:
        pptx_add_textbox(title_slide, Inches(0.88), Inches(3.55), Inches(10.8), Inches(0.9), subtitle, font_size=16, color="CFD7E6")
    pptx_add_textbox(title_slide, Inches(0.88), Inches(6.48), Inches(7), Inches(0.35), "Prepared by Atlas  •  " + _datetime.date.today().isoformat(), font_size=8.5, color="AEB8CB")

    # Parse explicit slides. If the SLM omitted ## headings, make useful slides from its blocks.
    # When a title heading is present, the first paragraph is treated as the title-slide subtitle,
    # not as a duplicate Overview slide.
    ppt_content = []
    title_heading_seen = False
    subtitle_skipped = False
    for b in raw_content:
        if b["type"] == "heading" and b["level"] == 1 and not title_heading_seen:
            title_heading_seen = True
            continue
        if title_heading_seen and not subtitle_skipped and b["type"] == "para":
            subtitle_skipped = True
            continue
        ppt_content.append(b)
    slides = []
    current = None
    for b in ppt_content:
        if b["type"] == "heading" and b["level"] == 2:
            if current is not None:
                slides.append(current)
            current = {"title": plain(b["text"]), "blocks": []}
        else:
            if current is None:
                current = {"title": "Overview", "blocks": []}
            current["blocks"].append(b)
    if current is not None:
        slides.append(current)
    if not slides:
        slides = [{"title": "Overview", "blocks": [{"type": "para", "text": "No presentation content was supplied."}]}]

    slide_number = 1
    for spec in slides:
        # Split unusually dense sections before rendering. The SLM is guided not to do this,
        # but deterministic splitting prevents an unreadable slide when it ignores the instruction.
        units = []
        for b in spec["blocks"]:
            if b["type"] in ("bullet", "number"):
                for item in b["items"]:
                    units.append({"type": b["type"], "items": [item]})
            elif b["type"] == "table" and len(b["rows"]) > 9:
                # Repeat the header across multiple table slides instead of shrinking a dense
                # table until it becomes unreadable. Eight data rows fit comfortably at 13 pt.
                header, data_rows = b["rows"][0], b["rows"][1:]
                for start in range(0, len(data_rows), 8):
                    units.append({"type": "table", "rows": [header] + data_rows[start:start + 8]})
            else:
                units.append(b)
        chunks = []
        cur = []
        budget = 0
        for b in units:
            weight = 4 if b["type"] == "table" else 2 if b["type"] in ("para", "quote") else 1
            # Table slides have a dedicated layout. Keep at most one table per slide so
            # additional tables cannot be silently dropped by the table-layout branch.
            has_table = any(item["type"] == "table" for item in cur)
            if cur and (budget + weight > 8 or (b["type"] == "table" and has_table) or (has_table and b["type"] != "table")):
                chunks.append(cur)
                cur = []
                budget = 0
            cur.append(b)
            budget += weight
        if cur or not chunks:
            chunks.append(cur)

        for ci, chunk in enumerate(chunks):
            slide = prs.slides.add_slide(prs.slide_layouts[6])
            slide.background.fill.solid()
            slide.background.fill.fore_color.rgb = light
            slide.shapes.add_shape(MSO_SHAPE.RECTANGLE, 0, 0, Inches(0.16), H).fill.solid()
            side = slide.shapes[-1]
            side.fill.fore_color.rgb = accent
            side.line.fill.background()

            slide_title = spec["title"] if ci == 0 else spec["title"] + "  •  continued"
            pptx_add_textbox(slide, Inches(0.72), Inches(0.42), Inches(11.5), Inches(0.65), slide_title, font_size=23, bold=True, color="172033")
            slide.shapes.add_shape(MSO_SHAPE.RECTANGLE, Inches(0.72), Inches(1.18), Inches(1.0), Inches(0.04)).fill.solid()
            accent_line = slide.shapes[-1]
            accent_line.fill.fore_color.rgb = accent
            accent_line.line.fill.background()

            tables = [b for b in chunk if b["type"] == "table"]
            cards = []
            groups = []
            active_group = None
            for b in chunk:
                if b["type"] == "heading" and b["level"] == 3:
                    active_group = {"title": plain(b["text"]), "items": []}
                    groups.append(active_group)
                elif b["type"] in ("bullet", "number") and active_group is not None:
                    active_group["items"].extend(b["items"])
                elif active_group is not None and b["type"] == "para":
                    active_group["items"].append(b["text"])
                else:
                    cards.append(b)

            if len(groups) in (2, 3) and not tables:
                lefts = [Inches(0.82), Inches(4.78), Inches(8.74)] if len(groups) == 3 else [Inches(0.82), Inches(6.64)]
                widths = [Inches(3.55)] * len(groups) if len(groups) == 3 else [Inches(5.35)] * len(groups)
                for gi, g in enumerate(groups):
                    shape = slide.shapes.add_shape(MSO_SHAPE.ROUNDED_RECTANGLE, lefts[gi], Inches(1.62), widths[gi], Inches(4.7))
                    shape.fill.solid()
                    shape.fill.fore_color.rgb = RGBColor.from_string("FFFFFF")
                    shape.line.color.rgb = RGBColor.from_string("DDE3EC")
                    tf = shape.text_frame
                    tf.clear()
                    tf.margin_left = Inches(0.22)
                    tf.margin_right = Inches(0.18)
                    tf.margin_top = Inches(0.18)
                    r = tf.paragraphs[0].add_run()
                    r.text = g["title"]
                    r.font.name = "Aptos"
                    r.font.size = Pt(16)
                    r.font.bold = True
                    r.font.color.rgb = accent
                    for item in g["items"][:6]:
                        pptx_add_rich_paragraph(tf, item, font_size=13.5, color="253046", bullet=True)
            elif tables:
                table = tables[0]
                pptx_add_table(slide, table["rows"], Inches(0.78), Inches(1.62), Inches(11.75), Inches(3.65))
                other = [b for b in cards if b is not table]
                if other:
                    note_lines = []
                    for item in other:
                        if item["type"] in ("para", "quote"):
                            note_lines.append(plain(item.get("text", "")))
                        elif item["type"] in ("bullet", "number"):
                            note_lines.extend("• " + plain(x) for x in item.get("items", []))
                    if note_lines:
                        note_shape = slide.shapes.add_textbox(Inches(0.82), Inches(5.45), Inches(11.6), Inches(1.0))
                        tf = note_shape.text_frame
                        tf.clear()
                        tf.word_wrap = True
                        for ni, line in enumerate(note_lines[:4]):
                            paragraph = tf.paragraphs[0] if ni == 0 else tf.add_paragraph()
                            paragraph.text = line[:350]
                            paragraph.font.name = "Aptos"
                            paragraph.font.size = Pt(10.5)
                            paragraph.font.color.rgb = muted
            else:
                tf_shape = slide.shapes.add_textbox(Inches(0.82), Inches(1.58), Inches(11.6), Inches(4.85))
                tf = tf_shape.text_frame
                tf.clear()
                tf.word_wrap = True
                tf.margin_left = 0
                tf.margin_right = 0
                first = True
                for b in cards:
                    typ = b["type"]
                    if typ == "para":
                        p = tf.paragraphs[0] if first else tf.add_paragraph()
                        p.text = plain(b["text"])
                        p.font.name = "Aptos"
                        p.font.size = Pt(16)
                        p.font.color.rgb = muted
                        p.space_after = Pt(12)
                    elif typ in ("bullet", "number"):
                        for item in b["items"]:
                            p = tf.paragraphs[0] if first else tf.add_paragraph()
                            p.text = "• " + plain(item)
                            p.font.name = "Aptos"
                            p.font.size = Pt(17)
                            p.font.color.rgb = dark
                            p.space_after = Pt(10)
                    elif typ == "quote":
                        p = tf.paragraphs[0] if first else tf.add_paragraph()
                        p.text = "“" + plain(b["text"]) + "”"
                        p.font.name = "Aptos"
                        p.font.size = Pt(15)
                        p.font.italic = True
                        p.font.color.rgb = muted
                        p.space_after = Pt(10)
                    elif typ == "image":
                        path = safe_image_path(b["path"])
                        if path:
                            try:
                                slide.shapes.add_picture(path, Inches(6.9), Inches(1.8), width=Inches(5.1))
                            except Exception:
                                pass
                    first = False
            slide_footer(slide, slide_number, W, H)
            slide_number += 1

    if len(prs.slides) < 2:
        slide = prs.slides.add_slide(prs.slide_layouts[6])
        pptx_add_textbox(slide, Inches(0.8), Inches(2), Inches(11.5), Inches(1), "Overview", font_size=24, bold=True)
        slide_footer(slide, slide_number, W, H)

    prs.save(OUT_PATH)
    verified = Presentation(OUT_PATH)
    if len(verified.slides) < 2:
        raise SystemExit("PPTX validation failed: content slides were not created")
    for idx, slide in enumerate(list(verified.slides)[1:], start=2):
        texts = [shape.text.strip() for shape in slide.shapes if hasattr(shape, "text") and shape.text.strip()]
        if not texts:
            raise SystemExit("PPTX validation failed: slide %d is empty" % idx)
        if len(texts[0]) == 0:
            raise SystemExit("PPTX validation failed: slide %d has no title" % idx)
    print("Slides: %d" % len(verified.slides))


def normalized_text(value):
    return " ".join((value or "").split()).casefold()

def extract_rendered_text(path, fmt):
    if fmt == "docx":
        from docx import Document as DocxDocument
        doc = DocxDocument(path)
        pieces = [p.text for p in doc.paragraphs]
        for table in doc.tables:
            for row in table.rows:
                pieces.extend(cell.text for cell in row.cells)
        return "\n".join(pieces)
    if fmt == "pdf":
        from pypdf import PdfReader
        return "\n".join(page.extract_text() or "" for page in PdfReader(path).pages)
    if fmt == "pptx":
        from pptx import Presentation as PptxPresentation
        deck = PptxPresentation(path)
        pieces = []
        for slide in deck.slides:
            for shape in slide.shapes:
                if getattr(shape, "has_text_frame", False):
                    pieces.append(shape.text)
                if getattr(shape, "has_table", False):
                    for row in shape.table.rows:
                        pieces.extend(cell.text for cell in row.cells)
        return "\n".join(pieces)
    raise SystemExit("unsupported output format: " + fmt)

def validate_rendered_content(blocks, path, fmt):
    rendered = normalized_text(extract_rendered_text(path, fmt))
    required = []
    for block in blocks:
        if block.get("type") == "heading":
            required.append(block.get("text", ""))
        elif block.get("type") in ("para", "quote"):
            required.append(plain(block.get("text", "")))
        elif block.get("type") in ("bullet", "number"):
            required.extend(plain(item) for item in block.get("items", []))
        elif block.get("type") == "table":
            required.extend(plain(cell) for row in block.get("rows", []) for cell in row)
    missing = [value for value in required if value.strip() and normalized_text(value) not in rendered]
    if missing:
        raise SystemExit("Rendered content validation failed: %d expected text block(s) are missing; first missing block: %s" % (len(missing), missing[0][:120]))

blocks = parse_document_spec(SPEC_PATH)
os.makedirs(os.path.dirname(OUT_PATH) or ".", exist_ok=True)

if FMT == "docx":
    render_docx(blocks)
elif FMT == "pdf":
    render_pdf(blocks)
elif FMT == "pptx":
    render_pptx(blocks)
else:
    raise SystemExit("unsupported format: " + FMT)

validate_rendered_content(blocks, OUT_PATH, FMT)
print("Content validation: passed")
print("Created: " + OUT_PATH)
