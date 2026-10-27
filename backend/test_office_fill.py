"""F4-M5: filling an existing Office file.

Only safe places are filled: {{placeholder}} text that sits whole in one run
(Word, PowerPoint, an Excel cell) and Excel names that point to one cell.
Workbooks with charts, pivots, images, slicers, external links or macros are
refused (openpyxl could drop them). Values are text or numbers, never
formulas. No real model is called here.
"""

import test_guard as _guard  # first: refuses any database but the test one

import asyncio
import base64
import io
import json
import zipfile

from docx import Document
from fastapi.testclient import TestClient
from openpyxl import Workbook, load_workbook
from openpyxl.chart import BarChart, Reference
from openpyxl.workbook.defined_name import DefinedName
from pptx import Presentation

from app.services.ai_providers import AIProvider, Availability
from app.services.ai_providers.base import STRUCTURED
from app.services.office import fill
from app.services.office.draft import FRIENDLY_FAILURE, OfficeDraftError
from session_fixture import ScratchVault, bearer

passed = 0


def check(name, run):
    global passed
    run()
    passed += 1
    print(f"ok - {name}")


def letter() -> bytes:
    doc = Document()
    doc.add_paragraph("Kepada Yth. {{penerima}},")
    intro = doc.add_paragraph()
    bold = intro.add_run("Tanggal: {{tanggal}}")
    bold.bold = True
    split = doc.add_paragraph()
    split.add_run("Nomor {{no")
    split.add_run("mor}} tidak utuh")
    table = doc.add_table(rows=1, cols=2)
    table.cell(0, 0).text = "Jabatan"
    table.cell(0, 1).text = "{{jabatan}}"
    out = io.BytesIO()
    doc.save(out)
    return out.getvalue()


def workbook(chart: bool = False) -> bytes:
    book = Workbook()
    sheet = book.active
    sheet.title = "Form"
    sheet["A1"] = "Nama"
    sheet["B1"] = "{{nama}}"
    sheet["A2"] = "Gaji"
    sheet["B2"].number_format = "#,##0.00"
    sheet["A3"] = "Total"
    sheet["B3"] = "=B2*12"
    book.defined_names["gaji"] = DefinedName("gaji", attr_text="Form!$B$2")
    if chart:
        plot = BarChart()
        plot.add_data(Reference(sheet, min_col=2, min_row=1, max_row=3))
        sheet.add_chart(plot, "D2")
    out = io.BytesIO()
    book.save(out)
    return out.getvalue()


def deck() -> bytes:
    presentation = Presentation()
    slide = presentation.slides.add_slide(presentation.slide_layouts[1])
    slide.shapes.title.text = "Laporan {{periode}}"
    slide.placeholders[1].text = "Penjualan naik"
    out = io.BytesIO()
    presentation.save(out)
    return out.getvalue()


def targets_are_found_only_where_filling_is_safe():
    found = fill.find_targets("docx", letter())
    assert [target.key for target in found.targets] == ["penerima", "tanggal", "jabatan"]
    assert found.skipped == ["nomor"], "a placeholder split across runs is reported, not filled"
    assert "Tanggal" in found.targets[1].context
    sheet_targets = fill.find_targets("xlsx", workbook())
    assert sorted(target.key for target in sheet_targets.targets) == ["gaji", "nama"]
    assert [target.key for target in fill.find_targets("pptx", deck()).targets] == ["periode"]


def unsafe_workbooks_are_refused():
    for bytes_, why in [(workbook(chart=True), "chart")]:
        try:
            fill.find_targets("xlsx", bytes_)
        except fill.FillError as error:
            assert why in str(error).lower(), str(error)
        else:
            raise AssertionError(f"{why} was accepted")
    macro = io.BytesIO()
    with zipfile.ZipFile(macro, "w") as archive, zipfile.ZipFile(io.BytesIO(workbook())) as source:
        for name in source.namelist():
            archive.writestr(name, source.read(name))
        archive.writestr("xl/vbaProject.bin", b"x")
    try:
        fill.find_targets("xlsx", macro.getvalue())
    except fill.FillError as error:
        assert "macro" in str(error).lower()
    else:
        raise AssertionError("a macro was accepted")


def values_are_written_without_touching_the_rest():
    filled = fill.apply_values("docx", letter(), {"penerima": "Bapak Budi", "tanggal": "27 Oktober 2026", "jabatan": "Manajer"})
    doc = Document(io.BytesIO(filled))
    texts = [paragraph.text for paragraph in doc.paragraphs]
    assert texts[0] == "Kepada Yth. Bapak Budi,"
    assert doc.paragraphs[1].runs[0].bold and doc.paragraphs[1].text == "Tanggal: 27 Oktober 2026", "formatting kept"
    assert texts[2] == "Nomor {{nomor}} tidak utuh", "an unsafe placeholder is left as it was"
    assert doc.tables[0].cell(0, 1).text == "Manajer"

    filled_book = fill.apply_values("xlsx", workbook(), {"nama": "=HYPERLINK(\"x\")", "gaji": 4500000})
    sheet = load_workbook(io.BytesIO(filled_book))["Form"]
    assert sheet["B1"].value == "=HYPERLINK(\"x\")" and sheet["B1"].data_type == "s", "a value is never a formula"
    assert sheet["B2"].value == 4500000 and sheet["B2"].number_format == "#,##0.00"
    assert sheet["B3"].value == "=B2*12", "existing formulas stay"

    filled_deck = fill.apply_values("pptx", deck(), {"periode": "Q3 2026"})
    assert Presentation(io.BytesIO(filled_deck)).slides[0].shapes.title.text == "Laporan Q3 2026"


class ScriptedProvider(AIProvider):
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


def a_fill_draft_validates_the_reply_and_retries():
    good = {"values": {"penerima": "Ibu Sari", "tanggal": "1 November 2026", "jabatan": "Direktur"}}
    provider = ScriptedProvider([json.dumps({"values": {"penerima": "x"}}), json.dumps(good)])
    result = asyncio.run(fill.draft_fill("docx", letter(), "Isi untuk Ibu Sari, direktur, 1 November", provider))
    assert result.attempts == 2
    assert "missing" in provider.prompts[1]
    assert set(provider.schemas[0]["properties"]["values"]["required"]) == {"penerima", "tanggal", "jabatan"}
    assert "Kepada Yth. {{penerima}}" in provider.prompts[0], "the model sees where each place is"
    doc = Document(io.BytesIO(base64.b64decode(result.file_base64)))
    assert doc.paragraphs[0].text == "Kepada Yth. Ibu Sari,"
    assert result.review["targets"][0] == "{{penerima}} → Ibu Sari"
    assert result.review["skipped"] == ["nomor"]

    nothing = io.BytesIO()
    Document().save(nothing)
    try:
        asyncio.run(fill.draft_fill("docx", nothing.getvalue(), "x", ScriptedProvider([])))
    except fill.FillError as error:
        assert "{{name}}" in str(error)
    else:
        raise AssertionError("a file without places was accepted")

    try:
        asyncio.run(fill.draft_fill("docx", letter(), "x", ScriptedProvider(["{", "{", "{"])))
    except OfficeDraftError as error:
        assert str(error) == FRIENDLY_FAILURE
    else:
        raise AssertionError("three bad replies were accepted")


def the_fill_route_needs_a_session():
    from app import main

    vault = ScratchVault()
    try:
        client = TestClient(main.app)
        body = {"kind": "docx", "file_base64": base64.b64encode(letter()).decode(), "prompt": "isi"}
        assert client.post("/office/fill", json=body).status_code == 401
        session = bearer(vault.session(vault.account("filler")))
        main.office_provider_override = ScriptedProvider([json.dumps({"values": {"penerima": "A", "tanggal": "B", "jabatan": "C"}})])
        try:
            reply = client.post("/office/fill", json=body, headers=session)
            assert reply.status_code == 200, reply.text
            assert reply.json()["review"]["targets"][2] == "{{jabatan}} → C"
            chart = {**body, "kind": "xlsx", "file_base64": base64.b64encode(workbook(chart=True)).decode()}
            refused = client.post("/office/fill", json=chart, headers=session)
            assert refused.status_code == 422 and "chart" in refused.json()["detail"].lower()
        finally:
            main.office_provider_override = None
    finally:
        vault.close()


check("targets are found only where filling is safe", targets_are_found_only_where_filling_is_safe)
check("workbooks with charts or macros are refused", unsafe_workbooks_are_refused)
check("values are written without touching the rest", values_are_written_without_touching_the_rest)
check("a fill draft validates the reply and retries", a_fill_draft_validates_the_reply_and_retries)
check("the fill route needs a session", the_fill_route_needs_a_session)
print(f"\n{passed} office fill tests passed")
