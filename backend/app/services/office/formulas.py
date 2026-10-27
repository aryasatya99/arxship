"""Spreadsheet formulas a drafted template may hold.

Allowlist only: everyday math, logic, text, date and lookup functions over
references inside the workbook. Refused: any other function (WEBSERVICE,
CALL, REGISTER.ID, HYPERLINK, INDIRECT, …), DDE (`cmd|...`), external
workbooks (`[Book.xlsx]`), URLs, and references to sheets the workbook does
not have. Macros cannot appear: the file is .xlsx, built by ARXSHIP.
"""

from __future__ import annotations

import re

from openpyxl.formula.tokenizer import Token, Tokenizer
from openpyxl.utils.cell import range_boundaries

MAX_FORMULA_CHARS = 400
MAX_FORMULA_TOKENS = 200

ALLOWED_FUNCTIONS = frozenset({
    "SUM", "SUMIF", "SUMIFS", "SUMPRODUCT", "PRODUCT", "AVERAGE", "AVERAGEIF", "AVERAGEIFS",
    "MIN", "MAX", "MINIFS", "MAXIFS", "MEDIAN", "COUNT", "COUNTA", "COUNTBLANK", "COUNTIF", "COUNTIFS",
    "ROUND", "ROUNDUP", "ROUNDDOWN", "ABS", "INT", "MOD", "POWER", "SQRT", "CEILING", "FLOOR",
    "IF", "IFS", "IFERROR", "IFNA", "AND", "OR", "NOT", "XOR", "SWITCH", "ISBLANK", "ISNUMBER", "ISTEXT",
    "TODAY", "NOW", "DATE", "YEAR", "MONTH", "DAY", "WEEKDAY", "WEEKNUM", "EDATE", "EOMONTH",
    "NETWORKDAYS", "WORKDAY", "DATEDIF", "DAYS",
    "TEXT", "CONCAT", "CONCATENATE", "TEXTJOIN", "LEFT", "RIGHT", "MID", "LEN", "UPPER", "LOWER",
    "PROPER", "TRIM", "SUBSTITUTE", "VALUE", "FIND", "SEARCH", "REPT",
    "VLOOKUP", "HLOOKUP", "XLOOKUP", "INDEX", "MATCH", "XMATCH", "CHOOSE",
    "PMT", "FV", "PV", "NPV", "RATE",
})

# A1, $A$1, A1:B9, A:A, 1:1 (columns up to XFD).
_CELL = r"\$?[A-Z]{1,3}\$?[0-9]{1,7}"
_REFERENCE = re.compile(
    rf"^(?:{_CELL}(?::{_CELL})?|\$?[A-Z]{{1,3}}:\$?[A-Z]{{1,3}}|\$?[0-9]{{1,7}}:\$?[0-9]{{1,7}})$"
)


class FormulaError(ValueError):
    """Why a formula is refused; safe to show and to give back to the model."""


def validate_formula(
    formula: str, sheet_names: set[str], at: tuple[str, int, int] | None = None,
) -> None:
    """`at` is (sheet, column, row) of the formula's own cell: a formula that
    includes it is circular and refused."""
    if not formula.startswith("=") or len(formula) > MAX_FORMULA_CHARS:
        raise FormulaError(f"A formula starts with = and has at most {MAX_FORMULA_CHARS} characters")
    lowered = formula.lower()
    if "://" in lowered or "http:" in lowered or "https:" in lowered or "file:" in lowered or "www." in lowered:
        raise FormulaError("Formulas cannot contain links or web addresses")
    if "|" in formula:
        raise FormulaError("Formulas cannot use DDE (the | character)")
    if "[" in formula or "]" in formula:
        raise FormulaError("Formulas cannot refer to other workbooks")
    try:
        tokens = Tokenizer(formula).items
    except Exception as failure:
        raise FormulaError("The formula cannot be read") from failure
    if len(tokens) > MAX_FORMULA_TOKENS:
        raise FormulaError("The formula is too long")

    known = {name.lower() for name in sheet_names}
    for token in tokens:
        if token.type == Token.FUNC and token.subtype == Token.OPEN:
            name = token.value[:-1].upper()
            name = name.removeprefix("_XLFN.").removeprefix("_XLWS.")
            if name not in ALLOWED_FUNCTIONS:
                raise FormulaError(f"The function {name} is not allowed in a template")
        elif token.type == Token.OPERAND and token.subtype == Token.RANGE:
            reference = token.value
            sheet = None
            if "!" in reference:
                sheet, reference = reference.rsplit("!", 1)
                sheet = sheet.strip("'")
                if sheet.lower() not in known:
                    raise FormulaError(f"The formula refers to a sheet the workbook does not have: {sheet[:40]}")
            if not _REFERENCE.match(reference.upper()):
                raise FormulaError(f"The formula refers to something that is not a cell or range: {reference[:40]}")
            if at is not None and (sheet is None or sheet.lower() == at[0].lower()):
                _refuse_own_cell(reference, at[1], at[2])


# Functions that read numbers: a text column inside them is a mistake.
NUMERIC_FUNCTIONS = frozenset({"SUM", "AVERAGE", "MIN", "MAX", "PRODUCT", "MEDIAN"})


def numeric_columns_read(formula: str) -> list[tuple[str | None, int | None, int | None]]:
    """Columns (sheet or None, first, last) a formula reads as numbers: every
    reference in plain arithmetic, and the arguments of SUM, AVERAGE, …
    References inside other functions (lookups, COUNTIF, TEXT) are not
    counted. The formula has already passed `validate_formula`."""
    columns = []
    depth_numeric = []  # one flag per open function: does it read numbers?
    for token in Tokenizer(formula).items:
        if token.type == Token.FUNC and token.subtype == Token.OPEN:
            name = token.value[:-1].upper().removeprefix("_XLFN.")
            depth_numeric.append(name in NUMERIC_FUNCTIONS)
        elif token.type == Token.FUNC and token.subtype == Token.CLOSE:
            if depth_numeric:
                depth_numeric.pop()
        elif token.type == Token.OPERAND and token.subtype == Token.RANGE:
            if depth_numeric and not depth_numeric[-1]:
                continue
            reference = token.value
            sheet = None
            if "!" in reference:
                sheet, reference = reference.rsplit("!", 1)
                sheet = sheet.strip("'")
            min_col, _, max_col, _ = range_boundaries(reference.replace("$", "").upper())
            columns.append((sheet, min_col, max_col))
    return columns


def _refuse_own_cell(reference: str, column: int, row: int) -> None:
    min_col, min_row, max_col, max_row = range_boundaries(reference.replace("$", "").upper())
    inside_columns = (min_col is None or min_col <= column <= max_col)
    inside_rows = (min_row is None or min_row <= row <= max_row)
    if inside_columns and inside_rows:
        from openpyxl.utils import get_column_letter

        hint = ""
        if column > 2:
            hint = f"; use only other cells, for example =SUM(B{row}:{get_column_letter(column - 1)}{row}) for a row total"
        raise FormulaError(f"The formula includes its own cell (a circular reference){hint}")
