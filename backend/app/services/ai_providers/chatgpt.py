"""ChatGPT through the official OpenAI SDK (`pip install openai`)."""

from __future__ import annotations

from app.db.database import optional_env_setting

from .base import CHAT, STRUCTURED, AIProvider, Availability


class ChatGPTProvider(AIProvider):
    id = "chatgpt"
    name = "ChatGPT"
    capabilities = frozenset({CHAT, STRUCTURED})

    def model(self) -> str:
        return optional_env_setting("ARXSHIP_OPENAI_MODEL")

    async def availability(self) -> Availability:
        if not optional_env_setting("OPENAI_API_KEY") or not self.model():
            return Availability(False, "Not configured")
        try:
            import openai  # noqa: F401
        except ImportError:
            return Availability(False, "Not installed")
        return Availability(True, "Available")

    async def _complete(self, system: str, prompt: str, structured: bool, max_tokens: int) -> str:
        from openai import AsyncOpenAI

        client = AsyncOpenAI(api_key=optional_env_setting("OPENAI_API_KEY"), timeout=120.0, max_retries=1)
        extra = {"response_format": {"type": "json_object"}} if structured else {}
        response = await client.chat.completions.create(
            model=self.model(),
            messages=[{"role": "system", "content": system}, {"role": "user", "content": prompt}],
            max_completion_tokens=max_tokens,
            **extra,
        )
        return response.choices[0].message.content or ""
