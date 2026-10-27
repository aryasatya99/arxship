"""Presentation templates (.pptx): a title slide, then slides with a title,
bullet points and optional speaker notes, built with python-pptx on its
default template. Text is plain: no links, media or macros are written."""

from __future__ import annotations

import io

from pptx import Presentation

from .text import SpecError, clean, text_list

MAX_SLIDES = 30
MAX_BULLETS = 8
MAX_OUTPUT_BYTES = 10 * 1024 * 1024

__all__ = ["SpecError", "parse_spec", "build_pptx", "review", "JSON_SCHEMA", "INSTRUCTIONS"]

_TEXT = {"type": "string"}
JSON_SCHEMA = {
    "type": "object",
    "properties": {
        "title": _TEXT,
        "subtitle": _TEXT,
        "slides": {
            "type": "array",
            "minItems": 1,
            "maxItems": MAX_SLIDES,
            "items": {
                "type": "object",
                "properties": {
                    "title": _TEXT,
                    "bullets": {"type": "array", "maxItems": MAX_BULLETS, "items": _TEXT},
                    "notes": _TEXT,
                },
                "required": ["title", "bullets"],
            },
        },
    },
    "required": ["title", "slides"],
}

INSTRUCTIONS = """Draft a presentation as one JSON object with "title", "subtitle"
and "slides". Each slide has "title", "bullets" (2 to 5 short points, at most
8) and optional "notes" for the speaker. Give exactly the number of slides
the request asks for (not counting the title slide). Write in the language of
the request. Use placeholders in square brackets for facts the person must
supply, for example [Angka penjualan].
Example:
{"title": "Q3 Review", "subtitle": "Sales team", "slides": [
 {"title": "Results", "bullets": ["Revenue [amount]", "Growth [percent]"], "notes": "Start with the headline."},
 {"title": "Next steps", "bullets": ["Hire two people", "Open a new region"]}]}"""


def parse_spec(data) -> dict:
    if not isinstance(data, dict):
        raise SpecError("The reply must be one JSON object with title and slides")
    title = clean(data.get("title"), "The title", limit=200)
    subtitle = clean(data.get("subtitle"), "The subtitle", required=False, limit=300)
    slides = data.get("slides")
    if not isinstance(slides, list) or not slides:
        raise SpecError("The slides list must hold at least one slide")
    if len(slides) > MAX_SLIDES:
        raise SpecError(f"A presentation has at most {MAX_SLIDES} slides")
    parsed = []
    for index, slide in enumerate(slides, start=1):
        if not isinstance(slide, dict):
            raise SpecError(f"Slide {index} must be an object")
        bullets = slide.get("bullets")
        if isinstance(bullets, list) and len(bullets) > MAX_BULLETS:
            raise SpecError(f"Slide {index} has at most {MAX_BULLETS} bullets")
        parsed.append({
            "title": clean(slide.get("title"), f"The title of slide {index}", limit=200),
            "bullets": text_list(bullets, f"Bullets of slide {index}", MAX_BULLETS),
            "notes": clean(slide.get("notes"), f"Notes of slide {index}", required=False),
        })
    return {"title": title, "subtitle": subtitle, "slides": parsed}


def build_pptx(spec: dict) -> bytes:
    deck = Presentation()
    deck.core_properties.author = "ARXSHIP"
    deck.core_properties.title = spec["title"]
    cover = deck.slides.add_slide(deck.slide_layouts[0])
    cover.shapes.title.text = spec["title"]
    if spec["subtitle"]:
        cover.placeholders[1].text = spec["subtitle"]
    for slide_spec in spec["slides"]:
        slide = deck.slides.add_slide(deck.slide_layouts[1])
        slide.shapes.title.text = slide_spec["title"]
        body = slide.placeholders[1].text_frame
        for position, bullet in enumerate(slide_spec["bullets"]):
            paragraph = body.paragraphs[0] if position == 0 else body.add_paragraph()
            paragraph.text = bullet
        if slide_spec["notes"]:
            slide.notes_slide.notes_text_frame.text = slide_spec["notes"]
    output = io.BytesIO()
    deck.save(output)
    data = output.getvalue()
    if len(data) > MAX_OUTPUT_BYTES:
        raise SpecError("The presentation would be larger than 10 MB")
    return data


def review(spec: dict) -> dict:
    return {
        "title": spec["title"],
        "slides": [{"title": slide["title"], "bullets": len(slide["bullets"])} for slide in spec["slides"]],
    }
