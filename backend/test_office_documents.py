"""F4-M4: document (.docx) and presentation (.pptx) templates.

Same pipeline as spreadsheets: a JSON spec, strict checks, a file built by
python-docx / python-pptx. No real model is called here.
"""

import test_guard as _guard  # first: refuses any database but the test one

import asyncio
import base64
import io
import json
import zipfile

from docx import Document
from pptx import Presentation

from app.services.ai_providers import AIProvider, Availability
from app.services.ai_providers.base import STRUCTURED
from app.services.office import document, presentation
from app.services.office.draft import KINDS, draft_office_file

passed = 0


def check(name, run):
    global passed
    run()
    passed += 1
    print(f"ok - {name}")


LETTER = {
    "title": "Surat Permohonan Cuti",
    "sections": [
        {"heading": "Pembukaan", "paragraphs": ["Dengan hormat,", "Saya mengajukan cuti tahunan."]},
        {"heading": "Rincian", "bullets": ["Mulai: 3 November 2026", "Selesai: 7 November 2026"],
         "table": {"columns": ["Hari", "Tugas pengganti"], "rows": [["Senin", "Rina"], ["Selasa", "Budi"]]}},
        {"heading": "Penutup", "paragraphs": ["=cmd|' /c calc'!A0 stays plain text", "Hormat saya,\u0007"]},
    ],
}

DECK = {
    "title": "Rencana Peluncuran Produk",
    "subtitle": "Tim Pemasaran, 2026",
    "slides": [
        {"title": "Latar belakang", "bullets": ["Pasar tumbuh 12%", "Pesaing lambat"], "notes": "Sebut data riset."},
        {"title": "Target", "bullets": ["1.000 pengguna", "Retensi 40%"]},
        {"title": "Jadwal", "bullets": ["Beta: Desember", "Rilis: Februari"]},
        {"title": "Anggaran", "bullets": ["Iklan 60%", "Acara 40%"]},
        {"title": "Langkah berikut", "bullets": ["Setujui anggaran"]},
    ],
}


def no_code_parts(data):
    names = zipfile.ZipFile(io.BytesIO(data)).namelist()
    assert not any("vbaProject" in name or "embeddings" in name or "activeX" in name for name in names), names


def a_document_is_built_from_its_spec():
    spec = document.parse_spec(LETTER)
    data = document.build_docx(spec)
    no_code_parts(data)
    doc = Document(io.BytesIO(data))
    texts = [paragraph.text for paragraph in doc.paragraphs]
    assert texts[0] == "Surat Permohonan Cuti" and doc.paragraphs[0].style.name == "Title"
    assert "Pembukaan" in texts and "Mulai: 3 November 2026" in texts
    assert "Hormat saya," in texts, "control characters are dropped"
    assert doc.tables[0].cell(1, 1).text == "Rina"
    assert document.review(spec)["headings"] == ["Pembukaan", "Rincian", "Penutup"]
    assert doc.core_properties.author == "ARXSHIP"


def a_presentation_is_built_from_its_spec():
    spec = presentation.parse_spec(DECK)
    data = presentation.build_pptx(spec)
    no_code_parts(data)
    deck = Presentation(io.BytesIO(data))
    assert len(deck.slides) == 6, "a title slide and five content slides"
    assert deck.slides[0].shapes.title.text == "Rencana Peluncuran Produk"
    second = deck.slides[1]
    assert second.shapes.title.text == "Latar belakang"
    body = [shape for shape in second.placeholders if shape.placeholder_format.idx == 1][0]
    assert [p.text for p in body.text_frame.paragraphs] == ["Pasar tumbuh 12%", "Pesaing lambat"]
    assert second.notes_slide.notes_text_frame.text == "Sebut data riset."
    assert presentation.review(spec)["slides"][0] == {"title": "Latar belakang", "bullets": 2}


def bad_documents_and_decks_are_refused_with_a_reason():
    def reason(module, spec):
        try:
            module.parse_spec(spec)
        except module.SpecError as error:
            return str(error)
        return ""

    assert "sections" in reason(document, {"title": "x", "sections": []})
    assert "at most 40 sections" in reason(document, {"title": "x", "sections": [{"heading": "h", "paragraphs": ["p"]}] * 41})
    assert "table" in reason(document, {"title": "x", "sections": [{"heading": "h", "table": {"columns": ["a"], "rows": [["1", "2"]]}}]})
    assert "too long" in reason(document, {"title": "x", "sections": [{"heading": "h", "paragraphs": ["x" * 5000]}]})
    assert "slides" in reason(presentation, {"title": "x", "slides": []})
    assert "at most 8 bullets" in reason(presentation, {"title": "x", "slides": [{"title": "t", "bullets": ["b"] * 9}]})
    assert "at most 30 slides" in reason(presentation, {"title": "x", "slides": [{"title": "t", "bullets": []}] * 31})
    assert reason(presentation, "nope")


class ScriptedProvider(AIProvider):
    id = "scripted"
    name = "Scripted"
    capabilities = frozenset({STRUCTURED})

    def __init__(self, replies):
        self.replies = list(replies)
        self.schemas = []

    def model(self):
        return "scripted-model"

    async def availability(self):
        return Availability(True, "Available")

    async def _complete(self, system, prompt, structured, max_tokens, schema=None):
        self.schemas.append(schema)
        return self.replies.pop(0)


def drafts_of_each_kind_use_their_schema_and_type():
    for kind, spec, extension, opener in [
        ("document", LETTER, "docx", Document),
        ("presentation", DECK, "pptx", Presentation),
    ]:
        provider = ScriptedProvider([json.dumps({"wrong": True}), json.dumps(spec)])
        draft = asyncio.run(draft_office_file(kind, "make it", provider))
        assert (draft.kind, draft.extension, draft.attempts) == (kind, extension, 2)
        assert provider.schemas[0] == KINDS[kind].schema
        opener(io.BytesIO(base64.b64decode(draft.file_base64)))


check("a document is built from its spec", a_document_is_built_from_its_spec)
check("a presentation is built from its spec", a_presentation_is_built_from_its_spec)
check("bad documents and decks are refused with a reason", bad_documents_and_decks_are_refused_with_a_reason)
check("drafts of each kind use their schema and file type", drafts_of_each_kind_use_their_schema_and_type)
print(f"\n{passed} office document tests passed")
