"""Spreadsheet templates: the JSON spec a model drafts, its strict checks,
and the .xlsx ARXSHIP builds from it with openpyxl.

A spec is sheets of typed columns and rows. In a "text" column every value
is stored as text, even one starting with = + - or @ (it never becomes a
formula). In the other columns a value starting with = is a formula and must
pass `formulas.validate_formula`; anything else must fit the column's type.

A computed column carries one "formula", written for row 2; ARXSHIP copies
it into every row (references shift like Excel's fill-down), so a small model
cannot forget rows. A row's own formula (a total) is kept; any other value
in that column is replaced.

The total row is ARXSHIP's too: columns marked "total" get =SUM over every
data row, in one row added under them. A total row the model wrote anyway
(labelled Total, Jumlah, Subtotal…, or holding only SUM formulas) is dropped,
so a total never misses a row.
"""

from __future__ import annotations

import datetime as dt
import io
import re

from openpyxl import Workbook
from openpyxl.formula.translate import Translator
from openpyxl.styles import Font, PatternFill
from openpyxl.utils import get_column_letter

from .formulas import FormulaError, numeric_columns_read, validate_formula

MAX_SHEETS = 20
MAX_COLUMNS = 50
MAX_ROWS = 5000
MAX_CELLS = 100_000
MAX_TEXT_CHARS = 2000
MAX_OUTPUT_BYTES = 10 * 1024 * 1024

COLUMN_TYPES = ("text", "number", "integer", "currency", "percent", "date")
NUMBER_FORMATS = {
    "number": "#,##0.##",
    "integer": "0",
    "currency": "#,##0.00",
    "percent": "0.00%",
    "date": "yyyy-mm-dd",
}
_SHEET_NAME_FORBIDDEN = re.compile(r"[\[\]:*?/\\]")

JSON_SCHEMA = {
    "type": "object",
    "properties": {
        "title": {"type": "string"},
        "sheets": {
            "type": "array",
            "minItems": 1,
            "maxItems": MAX_SHEETS,
            "items": {
                "type": "object",
                "properties": {
                    "name": {"type": "string"},
                    "columns": {
                        "type": "array",
                        "minItems": 1,
                        "maxItems": MAX_COLUMNS,
                        "items": {
                            "type": "object",
                            "properties": {
                                "header": {"type": "string"},
                                "type": {"type": "string", "enum": list(COLUMN_TYPES)},
                                "formula": {"type": "string"},
                                "total": {"type": "boolean"},
                            },
                            "required": ["header", "type"],
                        },
                    },
                    "rows": {
                        "type": "array",
                        "items": {"type": "array", "items": {"type": ["string", "number", "null"]}},
                    },
                },
                "required": ["name", "columns", "rows"],
            },
        },
    },
    "required": ["sheets"],
}

INSTRUCTIONS = """Draft a spreadsheet as one JSON object with "title" and "sheets".
Each sheet has "name" (at most 31 characters, none of [ ] : * ? / \\),
"columns" (each {"header", "type"}; type is one of text, number, integer,
currency, percent, date) and "rows" (arrays with one value per column).
Rules:
- Headers are short words with spaces, in the language of the request.
- Give 4 to 8 realistic example rows.
- A column that is computed from others (difference, amount x price,
  duration) gets "formula": its formula for row 2, for example "=C2-B2" or
  "=D2*E2". ARXSHIP copies it into every row; leave that column null in rows.
- Do not write a total row. Mark each column whose amounts should be summed
  with "total": true; ARXSHIP adds the total row under all rows.
- Row 1 is the header row, so the first data row is row 2.
- Write every date exactly as YYYY-MM-DD, for example 2026-11-03 (not
  03/11/2026, not 3 Nov 2026). Numbers are plain numbers without currency signs.
- Formulas only in number, integer, currency or percent columns.
Example:
{"title": "Expenses", "sheets": [{"name": "March", "columns": [
 {"header": "Item", "type": "text"}, {"header": "Planned", "type": "currency", "total": true},
 {"header": "Actual", "type": "currency", "total": true},
 {"header": "Difference", "type": "currency", "formula": "=B2-C2", "total": true}],
 "rows": [["Rent", 1000, 1000, null], ["Food", 300, 340, null]]}]}"""


class SpecError(ValueError):
    """Why a spec is refused; safe to show and to give back to the model."""


def _text(value, what: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise SpecError(f"{what} must be a non-empty string")
    value = value.strip()
    if len(value) > MAX_TEXT_CHARS:
        raise SpecError(f"{what} is too long")
    return value


def parse_spec(data) -> dict:
    """The checked spec, or SpecError with a reason the model can act on."""
    if not isinstance(data, dict):
        raise SpecError("The reply must be one JSON object with a sheets list")
    sheets = data.get("sheets")
    if not isinstance(sheets, list) or not sheets:
        raise SpecError("The sheets list must hold at least one sheet")
    if len(sheets) > MAX_SHEETS:
        raise SpecError(f"A template has at most {MAX_SHEETS} sheets")
    names = [_sheet_name(sheet) for sheet in sheets]
    seen = set()
    for name in names:
        if name.lower() in seen:
            raise SpecError(f"The sheet name {name} is used twice")
        seen.add(name.lower())

    total_cells = 0
    parsed = []
    for sheet, name in zip(sheets, names, strict=True):
        columns = sheet.get("columns")
        if not isinstance(columns, list) or not columns or len(columns) > MAX_COLUMNS:
            raise SpecError(f"Sheet {name} needs 1 to {MAX_COLUMNS} columns")
        checked_columns = []
        for column in columns:
            if not isinstance(column, dict):
                raise SpecError(f"Each column of sheet {name} must be an object")
            header = _text(column.get("header"), f"A column header of sheet {name}")
            # Headers are words with spaces: "Tanggal_Mulai" becomes "Tanggal Mulai",
            # and stray punctuation around them goes (": Total" becomes "Total").
            header = _EDGE_PUNCTUATION.sub("", " ".join(header.replace("_", " ").split()))[:100]
            if not header:
                raise SpecError(f"Each column header of sheet {name} needs letters or digits")
            kind = column.get("type")
            if kind not in COLUMN_TYPES:
                raise SpecError(f"Column {header}: type must be one of {', '.join(COLUMN_TYPES)}")
            checked = {"header": header, "type": kind}
            formula = column.get("formula")
            if formula not in (None, ""):
                if kind == "text":
                    raise SpecError(f"Column {header} is a text column; formulas go in number columns")
                if not isinstance(formula, str) or not formula.startswith("="):
                    raise SpecError(f"The formula of column {header} must start with =")
                checked["formula"] = formula.strip()
            if column.get("total") is True:
                if kind == "text":
                    raise SpecError(f"Column {header} is a text column; only number columns get a total")
                checked["total"] = True
            checked_columns.append(checked)
        rows = sheet.get("rows")
        if not isinstance(rows, list) or len(rows) > MAX_ROWS:
            raise SpecError(f"Sheet {name} needs a rows list of at most {MAX_ROWS} rows")
        rows = [row for row in rows if not _model_total_row(row, checked_columns)]
        total_cells += (len(rows) + 1) * len(checked_columns)
        if total_cells > MAX_CELLS:
            raise SpecError(f"A template has at most {MAX_CELLS} cells")
        checked_rows = []
        for index, row in enumerate(rows, start=2):
            if not isinstance(row, list) or len(row) > len(checked_columns):
                raise SpecError(f"Row {index} of sheet {name} has more values than columns")
            row = row + [None] * (len(checked_columns) - len(row))
            row = [
                _fill_down(column, position + 1, index, value)
                for position, (value, column) in enumerate(zip(row, checked_columns, strict=True))
            ]
            checked_rows.append([
                _cell(value, column, names, f"{get_column_letter(position + 1)}{index} of sheet {name}", (name, position + 1, index))
                for position, (value, column) in enumerate(zip(row, checked_columns, strict=True))
            ])
        _refuse_math_on_text(name, checked_columns, checked_rows)
        has_total = bool(checked_rows) and any(column.get("total") for column in checked_columns)
        if has_total:
            checked_rows.append(_total_row(checked_columns, len(checked_rows)))
        parsed.append({"name": name, "columns": checked_columns, "rows": checked_rows, "has_total": has_total})

    title = data.get("title")
    return {"title": title.strip()[:200] if isinstance(title, str) else "", "sheets": parsed}


_EDGE_PUNCTUATION = re.compile(r"^[^\w(\[]+|[^\w)\]%]+$")
_TOTAL_LABEL = re.compile(r"^\s*(grand\s+)?(sub)?(total|jumlah|sum)\b", re.IGNORECASE)


def _model_total_row(row, columns: list[dict]) -> bool:
    """A total row the model wrote: labelled like one, or whose number cells
    hold only SUM formulas. ARXSHIP writes its own."""
    if not isinstance(row, list):
        return False
    labels = [value for value, column in zip(row, columns, strict=False) if column["type"] == "text" and isinstance(value, str) and value.strip()]
    if labels and _TOTAL_LABEL.match(labels[0]):
        return True
    numbers = [value for value, column in zip(row, columns, strict=False) if column["type"] != "text" and value not in (None, "")]
    return bool(numbers) and all(isinstance(value, str) and value.upper().startswith("=SUM(") for value in numbers)


def _total_row(columns: list[dict], data_rows: int) -> list:
    """Bold "Total" in the first text column, =SUM over rows 2..n+1 in each
    column marked total."""
    last = data_rows + 1
    row: list = [None] * len(columns)
    label_at = next((index for index, column in enumerate(columns) if column["type"] == "text"), None)
    if label_at is not None:
        row[label_at] = "Total"
    for index, column in enumerate(columns):
        if column.get("total"):
            letter = get_column_letter(index + 1)
            row[index] = {"formula": f"=SUM({letter}2:{letter}{last})", "total": True}
    return row


def _fill_down(column: dict, position: int, row: int, value):
    """The column's formula for this row, unless the row has its own formula."""
    formula = column.get("formula")
    if formula is None or (isinstance(value, str) and value.startswith("=")):
        return value
    origin = f"{get_column_letter(position)}2"
    try:
        return {"fill": Translator(formula, origin=origin).translate_formula(f"{get_column_letter(position)}{row}")}
    except Exception as failure:
        raise SpecError(f"The formula of column {column['header']} cannot be read") from failure


def _refuse_math_on_text(sheet: str, columns: list[dict], rows: list[list]) -> None:
    """A small model often multiplies by the wrong column; text columns are
    the case that is certainly wrong."""
    for index, row in enumerate(rows, start=2):
        for position, value in enumerate(row, start=1):
            if not isinstance(value, dict):
                continue
            for other_sheet, first, last in numeric_columns_read(value["formula"]):
                if other_sheet is not None and other_sheet.lower() != sheet.lower():
                    continue
                for column in range(first or 1, (last or len(columns)) + 1):
                    if column <= len(columns) and columns[column - 1]["type"] == "text":
                        raise SpecError(
                            f"The formula in {get_column_letter(position)}{index} of sheet {sheet} does arithmetic "
                            f"on the text column {columns[column - 1]['header']}; use a number column"
                        )


def _sheet_name(sheet) -> str:
    if not isinstance(sheet, dict):
        raise SpecError("Each sheet must be an object")
    name = sheet.get("name")
    if not isinstance(name, str) or not name.strip() or len(name.strip()) > 31 or _SHEET_NAME_FORBIDDEN.search(name):
        raise SpecError("Each sheet name must have 1 to 31 characters and none of [ ] : * ? / \\")
    return name.strip()


def _cell(value, column: dict, sheet_names: list[str], where: str, at: tuple[str, int, int]):
    kind = column["type"]
    if isinstance(value, dict):
        # A column formula filled into this row: checked like any formula.
        try:
            validate_formula(value["fill"], set(sheet_names), at)
        except FormulaError as failure:
            raise SpecError(f"The formula of column {column['header']} is refused: {failure}") from failure
        return {"formula": value["fill"], "column": True}
    if value is None or value == "":
        return None
    if kind == "text":
        if isinstance(value, bool):
            return str(value)
        if isinstance(value, (int, float)):
            return value
        return str(value)[:MAX_TEXT_CHARS]
    if isinstance(value, str) and value.startswith("="):
        try:
            validate_formula(value, set(sheet_names), at)
        except FormulaError as failure:
            raise SpecError(f"The formula in {where} is refused: {failure}") from failure
        return {"formula": value}
    if kind == "date":
        if isinstance(value, str):
            parsed = _date(value.strip())
            if parsed is not None:
                return parsed
        raise SpecError(f"{where} needs a date as YYYY-MM-DD")
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise SpecError(f"{where} needs a number (column {column['header']})")
    return int(value) if kind == "integer" else value


# Month names and abbreviations, Indonesian and English.
_MONTHS = {
    name: number
    for number, names in enumerate(
        [
            "januari january jan",
            "februari february feb peb",
            "maret march mar",
            "april apr",
            "mei may",
            "juni june jun",
            "juli july jul",
            "agustus august agu agt aug",
            "september sept sep",
            "oktober october okt oct",
            "november nopember nov nop",
            "desember december des dec",
        ],
        start=1,
    )
    for name in names.split()
}
_ISO = re.compile(r"(\d{4})[-/.](\d{1,2})[-/.](\d{1,2})(?:[T ]\d{1,2}:\d{2}(?::\d{2})?)?")
_NUMERIC = re.compile(r"(\d{1,2})[-/.](\d{1,2})[-/.](\d{4})")
_DAY_MONTH = re.compile(r"(\d{1,2})\s+([A-Za-z]+)\.?,?\s+(\d{4})")
_MONTH_DAY = re.compile(r"([A-Za-z]+)\.?\s+(\d{1,2}),?\s+(\d{4})")


def _date(text: str) -> dt.date | None:
    """A date in a common form, normalised: YYYY-MM-DD (with or without a
    time), YYYY/MM/DD, DD/MM/YYYY (day first, as in Indonesia, unless the
    day cannot be the month), DD-MM-YYYY, DD.MM.YYYY, "3 Nov 2026",
    "3 November 2026", "November 3, 2026"; month names in Indonesian or
    English. None when it is not a real date."""
    text = text.strip()

    def make(year: str, month: int | str | None, day: str) -> dt.date | None:
        try:
            return dt.date(int(year), int(month), int(day)) if month is not None else None
        except (TypeError, ValueError):
            return None

    if match := _ISO.fullmatch(text):
        return make(match[1], match[2], match[3])
    if match := _NUMERIC.fullmatch(text):
        first, second = int(match[1]), int(match[2])
        if second > 12 and first <= 12:
            first, second = second, first
        return make(match[3], second, str(first))
    if match := _DAY_MONTH.fullmatch(text):
        return make(match[3], _MONTHS.get(match[2].lower()), match[1])
    if match := _MONTH_DAY.fullmatch(text):
        return make(match[3], _MONTHS.get(match[1].lower()), match[2])
    return None


def build_xlsx(spec: dict) -> bytes:
    workbook = Workbook()
    workbook.remove(workbook.active)
    workbook.properties.creator = "ARXSHIP"
    if spec.get("title"):
        workbook.properties.title = spec["title"]
    header_font = Font(bold=True)
    header_fill = PatternFill("solid", fgColor="E8EEF7")
    total_font = Font(bold=True)
    for sheet_spec in spec["sheets"]:
        sheet = workbook.create_sheet(sheet_spec["name"])
        widths = []
        for position, column in enumerate(sheet_spec["columns"], start=1):
            cell = sheet.cell(row=1, column=position, value=column["header"])
            cell.data_type = "s"
            cell.font = header_font
            cell.fill = header_fill
            widths.append(len(column["header"]))
        for row_index, row in enumerate(sheet_spec["rows"], start=2):
            for position, (value, column) in enumerate(zip(row, sheet_spec["columns"], strict=True), start=1):
                if value is None:
                    continue
                cell = sheet.cell(row=row_index, column=position)
                if isinstance(value, dict):
                    cell.value = value["formula"]
                else:
                    cell.value = value
                    if isinstance(value, str):
                        # Text stays text: = + - @ never start a formula here.
                        cell.data_type = "s"
                if column["type"] in NUMBER_FORMATS:
                    cell.number_format = NUMBER_FORMATS[column["type"]]
                if sheet_spec.get("has_total") and row_index == len(sheet_spec["rows"]) + 1:
                    cell.font = total_font
                widths[position - 1] = max(widths[position - 1], min(len(str(cell.value)), 50))
        for position, width in enumerate(widths, start=1):
            sheet.column_dimensions[get_column_letter(position)].width = min(max(width + 2, 8), 52)
        sheet.freeze_panes = "A2"
        data_rows = len(sheet_spec["rows"]) - (1 if sheet_spec.get("has_total") else 0)
        if data_rows:
            last = get_column_letter(len(sheet_spec["columns"]))
            sheet.auto_filter.ref = f"A1:{last}{data_rows + 1}"
    output = io.BytesIO()
    workbook.save(output)
    data = output.getvalue()
    if len(data) > MAX_OUTPUT_BYTES:
        raise SpecError("The workbook would be larger than 10 MB")
    return data


def review(spec: dict) -> dict:
    """What the person checks before proposing the file: no cell contents."""
    sheets = []
    for sheet in spec["sheets"]:
        formulas = [
            f"{column['header']}: {column['formula']} in every row" for column in sheet["columns"] if column.get("formula")
        ]
        if sheet.get("has_total"):
            summed = [column["header"] for column in sheet["columns"] if column.get("total")]
            formulas.append(f"Total row: {', '.join(summed)} (rows 2-{len(sheet['rows'])})")
        for row in sheet["rows"]:
            for value in row:
                if isinstance(value, dict) and not value.get("column") and not value.get("total") and value["formula"] not in formulas:
                    formulas.append(value["formula"])
        sheets.append({
            "name": sheet["name"],
            "columns": [column["header"] for column in sheet["columns"]],
            "rows": len(sheet["rows"]),
            "formulas": formulas[:20],
        })
    return {"title": spec.get("title", ""), "sheets": sheets}
