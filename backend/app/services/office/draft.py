"""Draft an Office file: ask the model for a JSON spec (shaped by a JSON
schema), check it strictly, and build the file. A reply that fails the
checks is retried at most twice, with the reason; after that the request
fails with one friendly message. The model's text never becomes the file.
"""

from __future__ import annotations

import base64
import json
import time
from dataclasses import dataclass
from typing import Callable

from app.services.ai_providers import AIProvider
from app.services.ai_security import model_input_text, safe_label

from . import document, presentation, spreadsheet

FRIENDLY_FAILURE = "The template could not be made. Try a more specific request."
MAX_RETRIES = 2
MAX_REQUEST_CHARS = 2000
MAX_REPLY_TOKENS = 4096

SYSTEM = (
    "You draft Office templates as one JSON object that matches the given schema. "
    "Return only the JSON object. Do not invent personal data; use short example rows."
)


@dataclass(frozen=True)
class Kind:
    extension: str
    instructions: str
    schema: dict
    parse: Callable[[object], dict]
    build: Callable[[dict], bytes]
    review: Callable[[dict], dict]
    error: type[Exception]


KINDS: dict[str, Kind] = {
    "spreadsheet": Kind(
        extension="xlsx",
        instructions=spreadsheet.INSTRUCTIONS,
        schema=spreadsheet.JSON_SCHEMA,
        parse=spreadsheet.parse_spec,
        build=spreadsheet.build_xlsx,
        review=spreadsheet.review,
        error=spreadsheet.SpecError,
    ),
    "document": Kind(
        extension="docx",
        instructions=document.INSTRUCTIONS,
        schema=document.JSON_SCHEMA,
        parse=document.parse_spec,
        build=document.build_docx,
        review=document.review,
        error=document.SpecError,
    ),
    "presentation": Kind(
        extension="pptx",
        instructions=presentation.INSTRUCTIONS,
        schema=presentation.JSON_SCHEMA,
        parse=presentation.parse_spec,
        build=presentation.build_pptx,
        review=presentation.review,
        error=presentation.SpecError,
    ),
}


class OfficeDraftError(Exception):
    """The friendly message for the person; `last_reason` for the log only."""

    def __init__(self, message: str, last_reason: str = ""):
        super().__init__(message)
        self.last_reason = last_reason


@dataclass(frozen=True)
class OfficeDraft:
    kind: str
    extension: str
    file_base64: str
    review: dict
    attempts: int
    model: str
    seconds: float


async def draft_office_file(kind: str, request: str, provider: AIProvider) -> OfficeDraft:
    if kind not in KINDS:
        raise ValueError("Template kind is not available")
    spec_kind = KINDS[kind]
    request = safe_label(model_input_text(request), MAX_REQUEST_CHARS)
    if not request:
        raise ValueError("Describe the file to make")

    base_prompt = f"{spec_kind.instructions}\n\nRequest:\n{request}"
    prompt = base_prompt
    last_reason = ""
    started = time.monotonic()
    for attempt in range(1, MAX_RETRIES + 2):
        reply = await provider.generate_structured(SYSTEM, prompt, max_tokens=MAX_REPLY_TOKENS, schema=spec_kind.schema)
        try:
            data = json.loads(reply)
        except ValueError:
            last_reason = "The reply was not valid JSON (it must be one complete JSON object)"
        else:
            try:
                spec = spec_kind.parse(data)
                content = spec_kind.build(spec)
            except spec_kind.error as failure:
                last_reason = str(failure)
            else:
                return OfficeDraft(
                    kind=kind,
                    extension=spec_kind.extension,
                    file_base64=base64.b64encode(content).decode("ascii"),
                    review=spec_kind.review(spec),
                    attempts=attempt,
                    model=provider.model(),
                    seconds=round(time.monotonic() - started, 1),
                )
        prompt = (
            f"{base_prompt}\n\nYour previous reply was rejected: {last_reason}.\n"
            "Return the whole JSON object again, corrected."
        )
    raise OfficeDraftError(FRIENDLY_FAILURE, last_reason)
