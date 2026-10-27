"""Fill an existing Office file (F4-M5).

Only safe places are filled:
- {{placeholder}} text that sits whole inside one run of a Word or
  PowerPoint paragraph (a placeholder split across runs by formatting is
  reported and left alone), or that is the whole value of an Excel cell;
- Excel names that point to a single cell.
The model returns one value per place (JSON, shaped by a schema); ARXSHIP
checks it and writes text or numbers only, never formulas. python-docx and
python-pptx change only the runs they fill. openpyxl rewrites a workbook and
can drop what it does not understand, so workbooks with charts, pivot
tables, images, slicers, form controls, external links or macros are refused.
"""

from __future__ import annotations

import base64
import io
import json
import re
import time
import zipfile
from dataclasses import dataclass

from app.services.ai_providers import AIProvider
from app.services.ai_security import model_input_text, safe_label

from .draft import FRIENDLY_FAILURE, MAX_RETRIES, SYSTEM, OfficeDraftError
from .text import clean

MAX_FILE_BYTES = 10 * 1024 * 1024
MAX_TARGETS = 100
MAX_VALUE_CHARS = 2000
PLACEHOLDER = re.compile(r"\{\{\s*([A-Za-z0-9_][A-Za-z0-9_ .\-]{0,40}?)\s*\}\}")

# Workbook parts openpyxl may drop, with the word the person sees.
_XLSX_UNSAFE = [
    ("xl/charts/", "charts"),
    ("pivottable", "pivot tables"),
    ("pivotcache", "pivot tables"),
    ("xl/media/", "images"),
    ("slicer", "slicers"),
    ("timeline", "timelines"),
    ("ctrlprops", "form controls"),
    ("externallink", "links to other workbooks"),
    ("threadedcomment", "threaded comments"),
]


class FillError(ValueError):
    """Why a file cannot be filled here; safe to show."""


@dataclass(frozen=True)
class Target:
    key: str
    label: str
    context: str


@dataclass(frozen=True)
class Found:
    targets: list[Target]
    skipped: list[str]


@dataclass(frozen=True)
class FillDraft:
    file_base64: str
    review: dict
    attempts: int
    model: str
    seconds: float


def _check_package(kind: str, data: bytes) -> None:
    if len(data) > MAX_FILE_BYTES:
        raise FillError("The file is larger than 10 MB")
    try:
        names = [name.lower() for name in zipfile.ZipFile(io.BytesIO(data)).namelist()]
    except zipfile.BadZipFile as failure:
        raise FillError("The file is not a readable Office file") from failure
    if any("vbaproject" in name for name in names):
        raise FillError("The file contains macros; ARXSHIP does not fill files with macros")
    if kind == "xlsx":
        found = sorted({word for part, word in _XLSX_UNSAFE if any(part in name for name in names)})
        if found:
            raise FillError(
                f"This workbook has {', '.join(found)}; filling it here could remove them. Fill it in Excel instead"
            )


def _placeholders_in(paragraph_runs: list, text: str) -> tuple[list[str], list[str]]:
    """Keys whole inside one run, and keys split across runs."""
    whole, split = [], []
    for match in PLACEHOLDER.finditer(text):
        key = match.group(1).strip()
        if any(match.group(0) in (run.text or "") for run in paragraph_runs):
            whole.append(key)
        else:
            split.append(key)
    return whole, split


def _docx_paragraphs(document):
    yield from document.paragraphs
    for table in document.tables:
        for row in table.rows:
            for cell in row.cells:
                yield from cell.paragraphs


def _pptx_paragraphs(presentation):
    for slide in presentation.slides:
        for shape in slide.shapes:
            if shape.has_text_frame:
                yield from shape.text_frame.paragraphs


def _open(kind: str, data: bytes):
    if kind == "docx":
        from docx import Document

        return Document(io.BytesIO(data))
    if kind == "pptx":
        from pptx import Presentation

        return Presentation(io.BytesIO(data))
    if kind == "xlsx":
        from openpyxl import load_workbook

        return load_workbook(io.BytesIO(data))
    raise FillError("Only .docx, .xlsx and .pptx files can be filled")


def _named_cells(book) -> list[tuple[str, object]]:
    cells = []
    for name, definition in book.defined_names.items():
        destinations = list(definition.destinations)
        if len(destinations) != 1:
            continue
        sheet_name, reference = destinations[0]
        reference = reference.replace("$", "")
        if sheet_name in book.sheetnames and ":" not in reference:
            cells.append((name, book[sheet_name][reference]))
    return cells


def _cell_context(cell) -> str:
    sheet = cell.parent
    left = sheet.cell(row=cell.row, column=cell.column - 1).value if cell.column > 1 else None
    above = sheet.cell(row=cell.row - 1, column=cell.column).value if cell.row > 1 else None
    parts = [f"sheet {sheet.title}, cell {cell.coordinate}"]
    if left not in (None, ""):
        parts.append(f"next to “{str(left)[:60]}”")
    if above not in (None, ""):
        parts.append(f"under “{str(above)[:60]}”")
    return ", ".join(parts)


def find_targets(kind: str, data: bytes) -> Found:
    _check_package(kind, data)
    try:
        opened = _open(kind, data)
    except FillError:
        raise
    except Exception as failure:
        raise FillError("The file is not a readable Office file") from failure
    targets: dict[str, Target] = {}
    skipped: list[str] = []
    if kind in ("docx", "pptx"):
        paragraphs = _docx_paragraphs(opened) if kind == "docx" else _pptx_paragraphs(opened)
        for paragraph in paragraphs:
            whole, split = _placeholders_in(list(paragraph.runs), paragraph.text)
            for key in whole:
                targets.setdefault(key, Target(key, f"{{{{{key}}}}}", paragraph.text[:160]))
            skipped.extend(key for key in split if key not in skipped)
    else:
        for sheet in opened.worksheets:
            for row in sheet.iter_rows():
                for cell in row:
                    if isinstance(cell.value, str):
                        match = PLACEHOLDER.fullmatch(cell.value.strip())
                        if match:
                            key = match.group(1).strip()
                            targets.setdefault(key, Target(key, f"{{{{{key}}}}}", _cell_context(cell)))
        for name, cell in _named_cells(opened):
            targets.setdefault(name, Target(name, f"{name} (named cell {cell.parent.title}!{cell.coordinate})", _cell_context(cell)))
    skipped = [key for key in skipped if key not in targets]
    if len(targets) > MAX_TARGETS:
        raise FillError(f"The file has more than {MAX_TARGETS} places to fill")
    return Found(list(targets.values()), skipped)


def _value(value, key: str):
    if isinstance(value, bool) or not isinstance(value, (str, int, float)):
        raise ValueError(f"The value for {key} must be text or a number")
    if isinstance(value, str):
        return clean(value, f"The value for {key}", required=False, limit=MAX_VALUE_CHARS)
    return value


def apply_values(kind: str, data: bytes, values: dict) -> bytes:
    opened = _open(kind, data)
    if kind in ("docx", "pptx"):
        paragraphs = _docx_paragraphs(opened) if kind == "docx" else _pptx_paragraphs(opened)
        for paragraph in paragraphs:
            for run in paragraph.runs:
                text = run.text or ""
                if "{{" not in text:
                    continue

                def replace(match):
                    key = match.group(1).strip()
                    return str(values[key]) if key in values else match.group(0)

                run.text = PLACEHOLDER.sub(replace, text)
    else:
        def put(cell, value):
            cell.value = value
            if isinstance(value, str):
                # A value is never a formula: = + - @ stay text.
                cell.data_type = "s"

        for sheet in opened.worksheets:
            for row in sheet.iter_rows():
                for cell in row:
                    if isinstance(cell.value, str):
                        match = PLACEHOLDER.fullmatch(cell.value.strip())
                        if match and match.group(1).strip() in values:
                            put(cell, values[match.group(1).strip()])
        for name, cell in _named_cells(opened):
            if name in values:
                put(cell, values[name])
    output = io.BytesIO()
    opened.save(output)
    result = output.getvalue()
    if len(result) > MAX_FILE_BYTES:
        raise FillError("The filled file would be larger than 10 MB")
    return result


INSTRUCTIONS = """Fill the places of an existing document. Return one JSON object
{"values": {...}} with exactly one value for each place listed below: text,
or a number for amounts. Use the request; where it gives no value, write a
short neutral placeholder such as "[to be filled]". Never write formulas."""


async def draft_fill(kind: str, data: bytes, request: str, provider: AIProvider) -> FillDraft:
    found = find_targets(kind, data)
    if not found.targets:
        raise FillError(
            "This file has no places to fill. Add {{name}} placeholders (or, in Excel, named cells) first"
        )
    request = safe_label(model_input_text(request), 2000)
    if not request:
        raise FillError("Describe what to fill in")
    keys = [target.key for target in found.targets]
    places = "\n".join(
        f"- {target.key}: {model_input_text(target.context)[:200]}" for target in found.targets
    )
    schema = {
        "type": "object",
        "properties": {
            "values": {
                "type": "object",
                "properties": {key: {"type": ["string", "number"]} for key in keys},
                "required": keys,
            }
        },
        "required": ["values"],
    }
    base_prompt = f"{INSTRUCTIONS}\n\nPlaces (name: where it is):\n{places}\n\nRequest:\n{request}"
    prompt = base_prompt
    reason = ""
    started = time.monotonic()
    for attempt in range(1, MAX_RETRIES + 2):
        reply = await provider.generate_structured(SYSTEM, prompt, max_tokens=2048, schema=schema)
        try:
            values = json.loads(reply).get("values")
            if not isinstance(values, dict):
                raise ValueError("The reply needs a values object")
            missing = [key for key in keys if key not in values]
            extra = [key for key in values if key not in keys]
            if missing:
                raise ValueError(f"Values are missing for: {', '.join(missing)}")
            if extra:
                raise ValueError(f"These are not places in the file: {', '.join(extra[:10])}")
            checked = {key: _value(values[key], key) for key in keys}
            content = apply_values(kind, data, checked)
        except FillError:
            raise
        except ValueError as failure:
            reason = str(failure) if not isinstance(failure, json.JSONDecodeError) else "The reply was not valid JSON"
        except AttributeError:
            reason = "The reply must be one JSON object with values"
        else:
            labels = {target.key: target.label for target in found.targets}
            return FillDraft(
                file_base64=base64.b64encode(content).decode("ascii"),
                review={
                    "targets": [f"{labels[key]} → {str(checked[key])[:80]}" for key in keys],
                    "skipped": found.skipped,
                },
                attempts=attempt,
                model=provider.model(),
                seconds=round(time.monotonic() - started, 1),
            )
        prompt = f"{base_prompt}\n\nYour previous reply was rejected: {reason}.\nReturn the whole JSON object again, corrected."
    raise OfficeDraftError(FRIENDLY_FAILURE, reason)
