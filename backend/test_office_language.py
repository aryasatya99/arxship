"""F4: templates follow the language of the request, and dates in common
forms become real dates. No real model is called here.
"""

import test_guard as _guard  # first: refuses any database but the test one

import asyncio
import datetime as dt
import json

from app.services.ai_providers import AIProvider, Availability
from app.services.ai_providers.base import STRUCTURED
from app.services.office import language, spreadsheet
from app.services.office.draft import draft_office_file

passed = 0


def check(name, run):
    global passed
    run()
    passed += 1
    print(f"ok - {name}")


class ScriptedProvider(AIProvider):
    id = "scripted"
    name = "Scripted"
    capabilities = frozenset({STRUCTURED})

    def __init__(self, replies):
        self.replies = list(replies)
        self.prompts = []

    def model(self):
        return "scripted-model"

    async def availability(self):
        return Availability(True, "Available")

    async def _complete(self, system, prompt, structured, max_tokens, schema=None):
        self.prompts.append(prompt)
        return self.replies.pop(0)


def the_request_language_is_recognised():
    for request in [
        "Anggaran bulanan rumah tangga: kategori, rencana, realisasi, selisih, dan total.",
        "Jadwal proyek renovasi kantor: tugas, penanggung jawab, tanggal mulai, tanggal selesai, durasi hari, status.",
        "Surat resmi undangan rapat koordinasi bulanan kepada seluruh kepala divisi",
        "Presentasi 5 slide tentang rencana peluncuran aplikasi tabungan untuk mahasiswa.",
    ]:
        assert language.request_language(request) == "Indonesian", request
    assert language.request_language("A monthly household budget with planned and actual columns") == "English"
    assert language.request_language("xlsx") is None, "too little to tell"


def english_labels_are_found_only_when_wholly_english():
    found = language.foreign_labels("Indonesian", ["Category", "Plan", "Realisasi", "Total", "Status", "Durasi Hari", "Start Date"])
    assert found == ["Category", "Plan", "Start Date"], found
    assert language.foreign_labels("Indonesian", ["Kategori", "Total", "Status", "Target", "Data"]) == []
    assert language.foreign_labels("English", ["Category"]) == [], "only Indonesian requests are checked"
    assert language.foreign_labels(None, ["Category"]) == []


SCHEDULE_EN = {"sheets": [{"name": "Project Schedule", "columns": [
    {"header": "Task", "type": "text"}, {"header": "Start Date", "type": "date"}, {"header": "Status", "type": "text"}],
    "rows": [["Pengecatan", "2026-11-03", "Belum"]]}]}
SCHEDULE_ID = {"sheets": [{"name": "Jadwal", "columns": [
    {"header": "Tugas", "type": "text"}, {"header": "Tanggal Mulai", "type": "date"}, {"header": "Status", "type": "text"}],
    "rows": [["Pengecatan", "3 Nov 2026", "Belum"]]}]}


def an_indonesian_request_gets_indonesian_labels():
    provider = ScriptedProvider([json.dumps(SCHEDULE_EN), json.dumps(SCHEDULE_ID)])
    result = asyncio.run(draft_office_file("spreadsheet", "Jadwal proyek renovasi kantor: tugas, tanggal mulai, status.", provider))
    assert "Write every sheet name, column header, title, heading and text in Indonesian" in provider.prompts[0]
    assert result.attempts == 2
    assert "in Indonesian, like the request" in provider.prompts[1] and "Project Schedule" in provider.prompts[1], provider.prompts[1]
    assert result.review["sheets"][0]["columns"] == ["Tugas", "Tanggal Mulai", "Status"]

    document = {"title": "Meeting Invitation", "sections": [{"heading": "Opening", "paragraphs": ["Dengan hormat,"]}]}
    fixed = {"title": "Undangan Rapat", "sections": [{"heading": "Pembuka", "paragraphs": ["Dengan hormat,"]}]}
    provider = ScriptedProvider([json.dumps(document), json.dumps(fixed)])
    result = asyncio.run(draft_office_file("document", "Surat undangan rapat untuk kepala divisi", provider))
    assert result.attempts == 2 and result.review["title"] == "Undangan Rapat"

    english = ScriptedProvider([json.dumps({**SCHEDULE_EN, "sheets": [{**SCHEDULE_EN["sheets"][0]}]})])
    asyncio.run(draft_office_file("spreadsheet", "A project schedule with tasks, start dates and status", english))
    assert "in Indonesian" not in english.prompts[0]


def dates_in_common_forms_become_dates():
    expected = dt.date(2026, 11, 3)
    for text in ["2026-11-03", "2026/11/03", "2026.11.03", "03/11/2026", "3/11/2026", "03-11-2026", "03.11.2026",
                 "3 Nov 2026", "3 November 2026", "3 Nopember 2026", "03 Nov. 2026", "November 3, 2026", "Nov 3 2026",
                 "2026-11-03T09:30", "2026-11-03 09:30:00"]:
        assert spreadsheet._date(text) == expected, text
    assert spreadsheet._date("11/23/2026") == dt.date(2026, 11, 23), "month first when the day cannot be the month"
    assert spreadsheet._date("1 Agustus 2026") == dt.date(2026, 8, 1)
    assert spreadsheet._date("17 Agt 2026") == dt.date(2026, 8, 17)
    assert spreadsheet._date("5 Mei 2026") == dt.date(2026, 5, 5)
    assert spreadsheet._date("31 Desember 2026") == dt.date(2026, 12, 31)
    for bad in ["31/02/2026", "tomorrow", "2026-13-01", "3 Foo 2026", ""]:
        assert spreadsheet._date(bad) is None, bad
    assert "exactly as YYYY-MM-DD, for example 2026-11-03" in spreadsheet.INSTRUCTIONS
    headers = spreadsheet.parse_spec({"sheets": [{"name": "Jadwal", "columns": [
        {"header": "Tanggal_Mulai", "type": "date"}, {"header": " Durasi__Hari ", "type": "number"}], "rows": []}]})
    assert [c["header"] for c in headers["sheets"][0]["columns"]] == ["Tanggal Mulai", "Durasi Hari"], "underscores become spaces"


check("the request language is recognised", the_request_language_is_recognised)
check("English labels are found only when wholly English", english_labels_are_found_only_when_wholly_english)
check("an Indonesian request gets Indonesian labels (retried with the reason)", an_indonesian_request_gets_indonesian_labels)
check("dates in common forms become dates", dates_in_common_forms_become_dates)
print(f"\n{passed} office language and date tests passed")
