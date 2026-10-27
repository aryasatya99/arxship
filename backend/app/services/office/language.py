"""The language a template is written in: the language of the request.

A small model often answers an Indonesian request with English headers, so
the request's language is named in the prompt, and labels (sheet names,
column headers, titles, headings) made only of English words are refused
with a reason the model can act on. Words both languages use (Total,
Status, Target, Data) are never counted as English.
"""

from __future__ import annotations

import re

# Common Indonesian words of requests; two distinct ones decide.
_INDONESIAN = frozenset("""
dan yang untuk dengan dari ke di ini itu atau pada dalam tentang kepada oleh
bulanan harian mingguan tahunan tanggal jumlah daftar surat rencana anggaran
jadwal nama harga barang stok gudang tugas penanggung jawab mulai selesai durasi
hari kategori realisasi selisih rumah tangga kantor proyek laporan rapat
undangan resmi presentasi peluncuran aplikasi tabungan mahasiswa karyawan
penjualan pembelian biaya pengeluaran pemasukan catatan keterangan kode satuan
nilai seluruh kepala divisi bahasa buat buatkan berisi
""".split())

_ENGLISH = frozenset("""
the and for with of to in on a an
category categories plan planned actual realization difference amount date dates
start end finish due duration days day task tasks owner responsible name names
item items price unit quantity qty value stock code description notes note
budget month monthly schedule project inventory cost costs income expense expenses
introduction background conclusion summary goals goal features feature users user
timeline next steps step overview opening closing details detail invitation meeting
letter report sales purchase subtotal remaining balance progress assigned
person team phase location warehouse product products launch benefits
""".split())

# Same word in both languages: never evidence of English.
_SHARED = frozenset("total status target data unit item format program media".split())

_WORD = re.compile(r"[^\W\d_]+", re.UNICODE)


def request_language(request: str) -> str | None:
    words = {word.lower() for word in _WORD.findall(request)}
    indonesian = len(words & _INDONESIAN)
    english = len(words & (_ENGLISH - _SHARED))
    if indonesian >= 2 and indonesian >= english:
        return "Indonesian"
    if english >= 2:
        return "English"
    return None


def prompt_line(language: str | None) -> str:
    if language is None:
        return ""
    return (
        f"Language: Write every sheet name, column header, title, heading and text in {language}, "
        "the language of the request."
    )


def foreign_labels(language: str | None, labels: list[str]) -> list[str]:
    """Labels made only of English words, for an Indonesian request."""
    if language != "Indonesian":
        return []
    found = []
    for label in labels:
        words = [word.lower() for word in _WORD.findall(label)]
        if words and all(word in _ENGLISH and word not in _SHARED for word in words):
            found.append(label)
    return found
