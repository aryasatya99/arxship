"""Gemini through the official Google Gen AI SDK (`pip install google-genai`)."""

from __future__ import annotations

from app.db.database import optional_env_setting

from .base import CHAT, STRUCTURED, AIProvider, Availability


class GeminiProvider(AIProvider):
    id = "gemini"
    name = "Gemini"
    capabilities = frozenset({CHAT, STRUCTURED})

    def model(self) -> str:
        return optional_env_setting("ARXSHIP_GEMINI_MODEL")

    async def availability(self) -> Availability:
        if not optional_env_setting("GEMINI_API_KEY") or not self.model():
            return Availability(False, "Not configured")
        try:
            from google import genai  # noqa: F401
        except ImportError:
            return Availability(False, "Not installed")
        return Availability(True, "Available")

    async def _complete(self, system: str, prompt: str, structured: bool, max_tokens: int) -> str:
        from google import genai
        from google.genai import types

        client = genai.Client(api_key=optional_env_setting("GEMINI_API_KEY"))
        config = types.GenerateContentConfig(
            system_instruction=system,
            max_output_tokens=max_tokens,
            response_mime_type="application/json" if structured else "text/plain",
        )
        response = await client.aio.models.generate_content(model=self.model(), contents=prompt, config=config)
        return response.text or ""
