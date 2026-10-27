"""F4-M3: spreadsheet templates from a local model.

The model returns a JSON spec (Ollama structured output with a JSON
schema); ARXSHIP validates it strictly, refuses unsafe formulas, builds the
.xlsx with openpyxl, and retries a bad draft at most twice with the error.
No real model is called here.
"""

import test_guard as _guard  # first: refuses any database but the test one

import asyncio
import base64
import io
import json
import zipfile

from fastapi.testclient import TestClient
from openpyxl import load_workbook

from app.services.ai_providers import AIProvider, Availability
from app.services.ai_providers.base import STRUCTURED
from app.services.office import formulas, spreadsheet
from app.services.office.draft import FRIENDLY_FAILURE, OfficeDraftError, draft_office_file
from session_fixture import ScratchVault, bearer

passed = 0


def check(name, run):
    global passed
    run()
    passed += 1
    print(f"ok - {name}")


SPEC = {
    "title": "Monthly budget",
    "sheets": [
        {
            "name": "Budget",
            "columns": [
                {"header": "Item", "type": "text"},
                {"header": "Planned", "type": "currency", "total": True},
                {"header": "Actual", "type": "currency", "total": True},
                {"header": "Difference", "type": "currency"},
            ],
            "rows": [
                ["Rent", 1200, 1200, "=B2-C2"],
                ["Food", 400, 455.5, "=B3-C3"],
                ["+62 812 555", None, None, None],
                ["-not a number", None, None, None],
                ["@mention", None, None, None],
                ["=SUM(A1:A2)", None, None, None],
                ["Total", "=SUM(B2:B3)", "=SUM(C2:C3)", "=IF(B8>C8,\"under\",\"over\")"],
            ],
        }
    ],
}


def refused(formula, sheets=("Budget",)):
    try:
        formulas.validate_formula(formula, set(sheets))
    except formulas.FormulaError:
        return True
    return False


def formulas_are_checked():
    for good in [
        "=SUM(B2:B10)",
        "=IF(AND(B2>0,C2<5),ROUND(B2*1.1,2),0)",
        "=IFERROR(VLOOKUP(A2,Budget!A:D,2,FALSE),\"\")",
        "=XLOOKUP(A2,A:A,B:B)",
        "=TEXT(TODAY(),\"yyyy-mm-dd\")",
        "=Budget!B2*2",
        "='Budget'!B2",
    ]:
        assert not refused(good), good
    for bad in [
        "=WEBSERVICE(\"https://example.com\")",
        "=CALL(\"kernel32\",\"x\")",
        "=REGISTER.ID(\"a\",\"b\")",
        "=HYPERLINK(\"https://example.com\",\"x\")",
        "=INDIRECT(\"A1\")",
        "=cmd|' /c calc'!A0",
        "=[Book2.xlsx]Sheet1!A1",
        "='[Book2.xlsx]Sheet1'!A1",
        "=\"http://example.com\"",
        "=Other!A1",
        "=FOO(A1)",
        "=SUM(" + "A1," * 300 + "A1)",
    ]:
        assert refused(bad), bad


def dates_in_common_forms_are_stored_as_dates():
    spec = spreadsheet.parse_spec({"sheets": [{"name": "A", "columns": [{"header": "Start", "type": "date"}], "rows": [["27/10/2026"], ["2026/10/28"]]}]})
    import datetime as dt
    assert spec["sheets"][0]["rows"] == [[dt.date(2026, 10, 27)], [dt.date(2026, 10, 28)]]


def text_that_looks_like_a_formula_stays_text():
    data = spreadsheet.build_xlsx(spreadsheet.parse_spec(SPEC))
    workbook = load_workbook(io.BytesIO(data))
    sheet = workbook["Budget"]
    assert sheet["D2"].value == "=B2-C2" and sheet["D2"].data_type == "f"
    # In a text column every value is text, "=" included.
    for cell in ("A4", "A5", "A6", "A7"):
        assert sheet[cell].data_type == "s", cell
    assert sheet["A4"].value == "+62 812 555"
    assert sheet["A1"].font.bold, "headers are bold"
    assert sheet.freeze_panes == "A2"
    assert "$" in sheet["B2"].number_format or "#,##0" in sheet["B2"].number_format
    names = zipfile.ZipFile(io.BytesIO(data)).namelist()
    assert not any("vbaProject" in name or "externalLink" in name for name in names), names
    assert len(data) < spreadsheet.MAX_OUTPUT_BYTES


def bad_specs_are_refused_with_a_reason():
    def reason(spec):
        try:
            spreadsheet.parse_spec(spec)
        except spreadsheet.SpecError as error:
            return str(error)
        return ""

    assert "sheet name" in reason({"sheets": [{"name": "a/b", "columns": [{"header": "x", "type": "text"}], "rows": []}]})
    assert "twice" in reason({"sheets": [
        {"name": "A", "columns": [{"header": "x", "type": "text"}], "rows": []},
        {"name": "a", "columns": [{"header": "x", "type": "text"}], "rows": []},
    ]})
    assert "at most 20 sheets" in reason({"sheets": [
        {"name": f"S{i}", "columns": [{"header": "x", "type": "text"}], "rows": []} for i in range(21)
    ]})
    assert "cells" in reason({"sheets": [
        {"name": "Big", "columns": [{"header": f"c{i}", "type": "text"} for i in range(50)],
         "rows": [["x"] * 50 for _ in range(2001)]},
    ]})
    assert "columns" in reason({"sheets": [{"name": "A", "columns": [{"header": "x", "type": "text"}], "rows": [["a", "b"]]}]})
    assert "formula" in reason({"sheets": [{"name": "A", "columns": [{"header": "x", "type": "number"}], "rows": [["=WEBSERVICE(\"x\")"]]}]})
    assert "number" in reason({"sheets": [{"name": "A", "columns": [{"header": "x", "type": "number"}], "rows": [["twelve"]]}]})
    # A formula that includes its own cell is circular.
    circular = {"sheets": [{"name": "A", "columns": [{"header": "x", "type": "number"}, {"header": "y", "type": "number"}],
                "rows": [[1, "=SUM(A2:B2)"]]}]}
    assert "its own cell" in reason(circular), reason(circular)
    row_total = {"sheets": [{"name": "A", "columns": [{"header": h, "type": "number"} for h in "abcde"],
                 "rows": [[1, 2, 3, 4, "=SUM(A2:E2)"]]}]}
    assert "for example =SUM(B2:D2)" in reason(row_total), reason(row_total)
    whole_column = {"sheets": [{"name": "A", "columns": [{"header": "x", "type": "number"}], "rows": [[1], ["=MAX(A:A)"]]}]}
    assert "its own cell" in reason(whole_column)
    # A row of only SUM formulas is the model's total row: dropped, not refused.
    assert reason({"sheets": [{"name": "A", "columns": [{"header": "x", "type": "number"}], "rows": [[1], ["=SUM(A:A)"]]}]}) == ""
    elsewhere = {"sheets": [{"name": "A", "columns": [{"header": "x", "type": "number"}, {"header": "y", "type": "number"}],
                 "rows": [[1, "=SUM(A2:A2)"], [2, "=B2*2"]]}]}
    assert reason(elsewhere) == "", reason(elsewhere)
    # Arithmetic on a text column is a mistake the model can fix.
    cols = [{"header": "Name", "type": "text"}, {"header": "Qty", "type": "integer"}, {"header": "Value", "type": "currency"}]
    text_math = {"sheets": [{"name": "A", "columns": cols, "rows": [["Pen", 2, "=B2*A2"]]}]}
    assert "text column Name" in reason(text_math), reason(text_math)
    text_sum = {"sheets": [{"name": "A", "columns": cols, "rows": [["Pen", 2, 3], ["Ink", 2, "=SUM(A2:A2)*B3"]]}]}
    assert "text column Name" in reason(text_sum), reason(text_sum)
    lookups = {"sheets": [{"name": "A", "columns": cols, "rows": [["Pen", 2, "=COUNTIF(A2:A2,\"Pen\")"]]}]}
    assert reason(lookups) == "", reason(lookups)
    # Dates in common forms are read; others are refused with the expected form.
    date_cols = [{"header": "Start", "type": "date"}]
    for good in ["2026-10-27", "27/10/2026", "27-10-2026", "2026/10/27"]:
        assert reason({"sheets": [{"name": "A", "columns": date_cols, "rows": [[good]]}]}) == "", good
    assert "YYYY-MM-DD" in reason({"sheets": [{"name": "A", "columns": date_cols, "rows": [["next week"]]}]})
    assert "type" in reason({"sheets": [{"name": "A", "columns": [{"header": "x", "type": "macro"}], "rows": []}]})
    assert reason("not an object")


class ScriptedProvider(AIProvider):
    """Answers with the next scripted reply; records each prompt and schema."""

    id = "scripted"
    name = "Scripted"
    capabilities = frozenset({STRUCTURED})

    def __init__(self, replies):
        self.replies = list(replies)
        self.prompts = []
        self.schemas = []

    def model(self):
        return "scripted-model"

    async def availability(self):
        return Availability(True, "Available")

    async def _complete(self, system, prompt, structured, max_tokens, schema=None):
        self.prompts.append(prompt)
        self.schemas.append(schema)
        return self.replies.pop(0)


def a_bad_draft_is_retried_with_its_error_then_built():
    provider = ScriptedProvider(["{not json", json.dumps({"sheets": [{"name": "A/B", "columns": [], "rows": []}]}), json.dumps(SPEC)])
    result = asyncio.run(draft_office_file("spreadsheet", "A monthly budget", provider))
    assert result.attempts == 3
    assert provider.schemas[0] and provider.schemas[0]["type"] == "object", "the JSON schema goes to the model"
    assert "not valid JSON" in provider.prompts[1], provider.prompts[1]
    assert "sheet name" in provider.prompts[2]
    workbook = load_workbook(io.BytesIO(base64.b64decode(result.file_base64)))
    assert workbook.sheetnames == ["Budget"]
    assert result.review["sheets"][0]["columns"] == ["Item", "Planned", "Actual", "Difference"]
    assert "Total row: Planned, Actual (rows 2-7)" in result.review["sheets"][0]["formulas"], result.review


def three_bad_drafts_end_with_a_friendly_message():
    provider = ScriptedProvider(["{", "[]", json.dumps({"sheets": []})])
    try:
        asyncio.run(draft_office_file("spreadsheet", "something", provider))
    except OfficeDraftError as error:
        assert str(error) == FRIENDLY_FAILURE
        assert error.last_reason, "the last reason is kept for the log"
    else:
        raise AssertionError("expected a failure")
    assert len(provider.prompts) == 3, "one try and two retries"


def the_route_needs_a_session_and_returns_the_file():
    from app import main

    vault = ScratchVault()
    try:
        client = TestClient(main.app)
        assert client.post("/office/draft", json={"kind": "spreadsheet", "prompt": "budget"}).status_code == 401
        session = bearer(vault.session(vault.account("office")))
        provider = ScriptedProvider([json.dumps(SPEC)])
        main.office_provider_override = provider
        try:
            reply = client.post("/office/draft", json={"kind": "spreadsheet", "prompt": "budget"}, headers=session)
            assert reply.status_code == 200, reply.text
            body = reply.json()
            assert body["kind"] == "spreadsheet" and body["extension"] == "xlsx"
            assert base64.b64decode(body["file_base64"]).startswith(b"PK")
            refused = client.post("/office/draft", json={"kind": "macro", "prompt": "x"}, headers=session)
            assert refused.status_code == 400
            provider.replies = ["{", "{", "{"]
            failed = client.post("/office/draft", json={"kind": "spreadsheet", "prompt": "budget"}, headers=session)
            assert failed.status_code == 422 and failed.json()["detail"] == FRIENDLY_FAILURE
        finally:
            main.office_provider_override = None
    finally:
        vault.close()


def a_column_formula_is_written_into_every_row():
    spec = {"sheets": [{"name": "Stock", "columns": [
        {"header": "Item", "type": "text"},
        {"header": "Qty", "type": "integer"},
        {"header": "Price", "type": "currency"},
        {"header": "Value", "type": "currency", "formula": "=B2*C2", "total": True},
        {"header": "Share", "type": "percent", "formula": "=D2/$D$6"},
    ], "rows": [["Pen", 10, 2.5], ["Ink", 3, 7, None], ["Pad", 5, 4, "=B4*C4+1"], ["Tape", 2, 1.25, 999],
                ["Total", "=SUM(B2:B5)", None, "=SUM(D2:D4)", None]]}]}
    parsed = spreadsheet.parse_spec(spec)
    rows = parsed["sheets"][0]["rows"]
    assert [row[3] for row in rows[:2]] == [{"formula": "=B2*C2", "column": True}, {"formula": "=B3*C3", "column": True}]
    assert rows[2][3] == {"formula": "=B4*C4+1"}, "a row's own formula is kept"
    assert rows[3][3] == {"formula": "=B5*C5", "column": True}, "the column formula wins over a typed value"
    assert rows[3][4] == {"formula": "=D5/$D$6", "column": True}, "absolute references stay"
    assert rows[4][3] == {"formula": "=SUM(D2:D5)", "total": True} and rows[4][4] is None, "ARXSHIP's total row, not the model's"
    sheet = load_workbook(io.BytesIO(spreadsheet.build_xlsx(parsed)))["Stock"]
    assert [sheet[f"D{row}"].value for row in range(2, 7)] == ["=B2*C2", "=B3*C3", "=B4*C4+1", "=B5*C5", "=SUM(D2:D5)"]
    assert sheet["E5"].value == "=D5/$D$6"
    assert spreadsheet.review(parsed)["sheets"][0]["formulas"][:2] == ["Value: =B2*C2 in every row", "Share: =D2/$D$6 in every row"]

    def reason(columns):
        try:
            spreadsheet.parse_spec({"sheets": [{"name": "A", "columns": columns, "rows": [["x", 1]]}]})
        except spreadsheet.SpecError as error:
            return str(error)
        raise AssertionError("accepted")

    assert "text column" in reason([{"header": "a", "type": "text", "formula": "=B2"}, {"header": "b", "type": "number"}])
    assert "refused" in reason([{"header": "a", "type": "text"}, {"header": "b", "type": "number", "formula": "=WEBSERVICE(\"x\")"}])
    assert "circular" in reason([{"header": "a", "type": "text"}, {"header": "b", "type": "number", "formula": "=B2+1"}]).lower()
    assert "text column" in reason([{"header": "a", "type": "text"}, {"header": "b", "type": "number", "formula": "=A2*2"}])
    assert spreadsheet.JSON_SCHEMA["properties"]["sheets"]["items"]["properties"]["columns"]["items"]["properties"]["formula"] == {"type": "string"}


def the_total_row_is_built_by_arxship_over_every_data_row():
    spec = {"sheets": [{"name": "Anggaran", "columns": [
        {"header": "Kategori", "type": "text"},
        {"header": "Rencana", "type": "currency", "total": True},
        {"header": "Realisasi", "type": "currency", "total": True},
        {"header": "Selisih", "type": "currency", "formula": "=B2-C2", "total": True},
        {"header": "Catatan", "type": "text"},
        {"header": ": Total ", "type": "number"},
    ], "rows": [["Sewa", 1000, 1000], ["Makan", 300, 340], ["Listrik", 200, 220], ["Transport", 150, 160],
                ["Total", "=SUM(B2:B4)", "=SUM(C2:C4)", None]]}]}
    parsed = spreadsheet.parse_spec(spec)
    sheet = parsed["sheets"][0]
    assert [c["header"] for c in sheet["columns"]][-1] == "Total", "stray punctuation is removed from headers"
    assert len(sheet["rows"]) == 5, "the model's own total row is dropped and one is added"
    total = sheet["rows"][-1]
    assert total[0] == "Total"
    assert total[1:4] == [{"formula": "=SUM(B2:B5)", "total": True}, {"formula": "=SUM(C2:C5)", "total": True},
                          {"formula": "=SUM(D2:D5)", "total": True}], total
    assert total[4] is None and total[5] is None, "columns not marked total stay empty"
    book = load_workbook(io.BytesIO(spreadsheet.build_xlsx(parsed)))["Anggaran"]
    assert book["A6"].value == "Total" and book["A6"].font.bold and book["B6"].value == "=SUM(B2:B5)"
    assert book.auto_filter.ref == "A1:F5", "the filter covers the data rows only"
    assert "Total row: Rencana, Realisasi, Selisih (rows 2-5)" in spreadsheet.review(parsed)["sheets"][0]["formulas"]

    for label in ["Jumlah", "TOTAL", "Grand Total", "Subtotal", "Total Pengeluaran"]:
        rows = spreadsheet.parse_spec({"sheets": [{"name": "A", "columns": [
            {"header": "Item", "type": "text"}, {"header": "Nilai", "type": "number", "total": True}],
            "rows": [["a", 1], ["b", 2], [label, 99]]}]})["sheets"][0]["rows"]
        assert [row[0] for row in rows] == ["a", "b", "Total"] and rows[-1][1]["formula"] == "=SUM(B2:B3)", (label, rows)
    unmarked = spreadsheet.parse_spec({"sheets": [{"name": "A", "columns": [
        {"header": "Item", "type": "text"}, {"header": "Nilai", "type": "number"}],
        "rows": [["a", 1], ["b", "=SUM(B2:B2)"]]}]})["sheets"][0]["rows"]
    assert len(unmarked) == 1, "a row of only SUM formulas is a model total row and is dropped"
    no_total = spreadsheet.parse_spec({"sheets": [{"name": "A", "columns": [{"header": "Item", "type": "text"}],
                                                   "rows": [["a"]]}]})["sheets"][0]["rows"]
    assert no_total == [["a"]], "no column marked total: no total row"
    for bad in [":", " - ", "..."]:
        try:
            spreadsheet.parse_spec({"sheets": [{"name": "A", "columns": [{"header": bad, "type": "text"}], "rows": []}]})
        except spreadsheet.SpecError as error:
            assert "letters or digits" in str(error)
        else:
            raise AssertionError(f"header {bad!r} accepted")
    try:
        spreadsheet.parse_spec({"sheets": [{"name": "A", "columns": [{"header": "Item", "type": "text", "total": True}], "rows": []}]})
    except spreadsheet.SpecError as error:
        assert "text column" in str(error)
    else:
        raise AssertionError("a text column was summed")
    columns_schema = spreadsheet.JSON_SCHEMA["properties"]["sheets"]["items"]["properties"]["columns"]["items"]["properties"]
    assert columns_schema["total"] == {"type": "boolean"}
    assert "Do not write a total row" in spreadsheet.INSTRUCTIONS


check("formulas: allowlist, no web, DDE, external or unknown references", formulas_are_checked)
check("the total row is built by ARXSHIP over every data row", the_total_row_is_built_by_arxship_over_every_data_row)
check("a column formula is written into every row", a_column_formula_is_written_into_every_row)
check("text starting with = + - @ that is not a valid formula stays text", text_that_looks_like_a_formula_stays_text)
check("bad specs are refused with a reason the model can use", bad_specs_are_refused_with_a_reason)
check("dates in common forms are stored as dates", dates_in_common_forms_are_stored_as_dates)
check("a bad draft is retried with its error, then built", a_bad_draft_is_retried_with_its_error_then_built)
check("three bad drafts end with a friendly message", three_bad_drafts_end_with_a_friendly_message)
check("the route needs a session and returns the file", the_route_needs_a_session_and_returns_the_file)
print(f"\n{passed} office spreadsheet tests passed")
