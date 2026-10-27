"""Document templates (.docx): a title and sections of headings,
paragraphs, bullet points and simple tables, built with python-docx. Text
is plain: no fields, links or macros are written."""

from __future__ import annotations

import io

from docx import Document

from .text import SpecError, clean, text_list

MAX_SECTIONS = 40
MAX_PARAGRAPHS = 20
MAX_BULLETS = 30
MAX_TABLE_COLUMNS = 10
MAX_TABLE_ROWS = 100
MAX_TOTAL_CHARS = 100_000
MAX_OUTPUT_BYTES = 10 * 1024 * 1024

__all__ = ["SpecError", "parse_spec", "build_docx", "review", "JSON_SCHEMA", "INSTRUCTIONS"]

_TEXT = {"type": "string"}
JSON_SCHEMA = {
    "type": "object",
    "properties": {
        "title": _TEXT,
        "sections": {
            "type": "array",
            "minItems": 1,
            "maxItems": MAX_SECTIONS,
            "items": {
                "type": "object",
                "properties": {
                    "heading": _TEXT,
                    "paragraphs": {"type": "array", "items": _TEXT},
                    "bullets": {"type": "array", "items": _TEXT},
                    "table": {
                        "type": "object",
                        "properties": {
                            "columns": {"type": "array", "items": _TEXT},
                            "rows": {"type": "array", "items": {"type": "array", "items": _TEXT}},
                        },
                        "required": ["columns", "rows"],
                    },
                },
                "required": ["heading"],
            },
        },
    },
    "required": ["title", "sections"],
}

INSTRUCTIONS = """Draft a document as one JSON object with "title" and "sections".
Each section has "heading" and any of "paragraphs" (full sentences),
"bullets" (short points) and "table" ({"columns": [...], "rows": [[...]]},
each row with one text per column). Write in the language of the request.
Use placeholders in square brackets for names, dates and numbers the person
must fill in, for example [Nama] or [Tanggal]. Keep it concise and formal
when the request asks for a letter.
Example:
{"title": "Leave Request", "sections": [
 {"heading": "Opening", "paragraphs": ["Dear [Manager],", "I would like to request leave."]},
 {"heading": "Details", "bullets": ["From: [Start date]", "To: [End date]"]},
 {"heading": "Closing", "paragraphs": ["Kind regards,", "[Name]"]}]}"""


def parse_spec(data) -> dict:
    if not isinstance(data, dict):
        raise SpecError("The reply must be one JSON object with title and sections")
    title = clean(data.get("title"), "The title", limit=200)
    sections = data.get("sections")
    if not isinstance(sections, list) or not sections:
        raise SpecError("The sections list must hold at least one section")
    if len(sections) > MAX_SECTIONS:
        raise SpecError(f"A document has at most {MAX_SECTIONS} sections")
    parsed = []
    total = len(title)
    for index, section in enumerate(sections, start=1):
        if not isinstance(section, dict):
            raise SpecError(f"Section {index} must be an object")
        heading = clean(section.get("heading"), f"The heading of section {index}", limit=200)
        paragraphs = text_list(section.get("paragraphs"), f"Paragraphs of section {index}", MAX_PARAGRAPHS)
        bullets = text_list(section.get("bullets"), f"Bullets of section {index}", MAX_BULLETS)
        table = _table(section.get("table"), index)
        total += len(heading) + sum(map(len, paragraphs)) + sum(map(len, bullets))
        if table:
            total += sum(len(cell) for row in table["rows"] for cell in row)
        if total > MAX_TOTAL_CHARS:
            raise SpecError(f"A document holds at most {MAX_TOTAL_CHARS} characters")
        parsed.append({"heading": heading, "paragraphs": paragraphs, "bullets": bullets, "table": table})
    return {"title": title, "sections": parsed}


def _table(value, section: int):
    if value is None:
        return None
    if not isinstance(value, dict):
        raise SpecError(f"The table of section {section} must be an object with columns and rows")
    columns = text_list(value.get("columns"), f"Table columns of section {section}", MAX_TABLE_COLUMNS)
    if not columns:
        raise SpecError(f"The table of section {section} needs columns")
    rows = value.get("rows")
    if not isinstance(rows, list) or len(rows) > MAX_TABLE_ROWS:
        raise SpecError(f"The table of section {section} has at most {MAX_TABLE_ROWS} rows")
    checked = []
    for row in rows:
        if not isinstance(row, list) or len(row) > len(columns):
            raise SpecError(f"A table row in section {section} has more cells than columns")
        cells = [clean(cell, f"A table cell in section {section}", required=False) if cell is not None else "" for cell in row]
        checked.append(cells + [""] * (len(columns) - len(cells)))
    return {"columns": columns, "rows": checked}


def build_docx(spec: dict) -> bytes:
    doc = Document()
    doc.core_properties.author = "ARXSHIP"
    doc.core_properties.title = spec["title"]
    doc.add_heading(spec["title"], level=0)
    for section in spec["sections"]:
        doc.add_heading(section["heading"], level=1)
        for paragraph in section["paragraphs"]:
            doc.add_paragraph(paragraph)
        for bullet in section["bullets"]:
            doc.add_paragraph(bullet, style="List Bullet")
        table = section["table"]
        if table:
            grid = doc.add_table(rows=1, cols=len(table["columns"]))
            grid.style = "Table Grid"
            for cell, header in zip(grid.rows[0].cells, table["columns"], strict=True):
                cell.text = header
                for run in cell.paragraphs[0].runs:
                    run.bold = True
            for row in table["rows"]:
                cells = grid.add_row().cells
                for cell, value in zip(cells, row, strict=True):
                    cell.text = value
    output = io.BytesIO()
    doc.save(output)
    data = output.getvalue()
    if len(data) > MAX_OUTPUT_BYTES:
        raise SpecError("The document would be larger than 10 MB")
    return data


def review(spec: dict) -> dict:
    return {"title": spec["title"], "headings": [section["heading"] for section in spec["sections"]]}
