"""Defense in depth around AI providers.

Authorization decides what context exists; these helpers only make sure
that what crosses the provider boundary carries no authority and no secrets,
and that what comes back carries no secrets, host paths, or internal
instructions. They are not the security boundary: a fully compromised model
still sees only the scoped text it was given and can only produce text.
"""

from __future__ import annotations

import re

REDACTED = "[REDACTED]"
PATH_REMOVED = "[path removed]"
# Host and vault-internal paths in text sent TO a model (documents, the
# question, action drafts). Output keeps PATH_REMOVED.
PATH_REDACTED = "[PATH_REDACTED]"
INSTRUCTIONS_WITHHELD = "I can't share ARXSHIP's internal instructions."

# A fence marker in any spelling: <untrusted>, </ UNTRUSTED >, &lt;/untrusted&gt;.
_FENCE_MARKER = re.compile(r"(<|&lt;)\s*/?\s*untrusted\s*(>|&gt;)", re.IGNORECASE)
_CONTROL = re.compile(r"[\x00-\x1f\x7f\u2028\u2029]")

# Explicit secret classes. Each keeps its label so answers stay readable.
_SECRET_PATTERNS: list[tuple[re.Pattern[str], str]] = [
    (re.compile(r"-----BEGIN [A-Z ]*PRIVATE KEY-----.*?(-----END [A-Z ]*PRIVATE KEY-----|\Z)", re.S), f"PRIVATE KEY {REDACTED}"),
    (re.compile(r"\b[a-z][a-z0-9+.-]*://[^\s:/@]+:[^\s@/]+@[^\s'\"<>]+", re.I), f"connection string {REDACTED}"),
    (re.compile(r"\bBearer\s+[A-Za-z0-9._~+/=-]{8,}", re.I), f"Bearer {REDACTED}"),
    (re.compile(r"\bsk-(?:ant-)?[A-Za-z0-9_-]{16,}"), REDACTED),
    (re.compile(r"\b(?:AKIA|ASIA)[A-Z0-9]{16}\b"), REDACTED),
    (re.compile(r"\bgh[pousr]_[A-Za-z0-9]{30,}\b"), REDACTED),
    (re.compile(r"\bxox[abpr]-[A-Za-z0-9-]{10,}"), REDACTED),
    (re.compile(r"\bAIza[0-9A-Za-z_-]{30,}"), REDACTED),
    (re.compile(r"\bses_[0-9a-f]{64}\b"), REDACTED),
    (re.compile(r"\$argon2(?:id|i|d)\$[^\s'\"]+"), REDACTED),
    (re.compile(r"\beyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}"), REDACTED),
]

# KEY=value / KEY: value where the key names a secret.
_ASSIGNMENT = re.compile(
    r"(?im)\b([A-Z0-9_.-]*(?:PASSWORD|PASSWD|SECRET|TOKEN|API[_-]?KEY|ACCESS[_-]?KEY|PRIVATE[_-]?KEY|CREDENTIALS?)[A-Z0-9_.-]*)"
    r"(\s*[:=]\s*)(\"[^\"\n]*\"|'[^'\n]*'|[^\s\"',;]+)"
)

# Absolute POSIX paths under a system root (/Users, /etc, /private/var, …) and
# home-relative paths (~/…). A path must start a token: "and/or", "24/7",
# "km/h", and URL paths such as https://example.com/etc are not matched.
_HOST_PATH = re.compile(
    r"(?<![\w.~/:])(?:/(?:Users|home|private|var|etc|root|Volumes|tmp|opt|Library|System|Applications|Network|usr|bin|sbin|dev|proc|sys|mnt|srv|boot|cores)\b(?:/[^\s'\"`<>)\]]*)?"
    r"|~/[^\s'\"`<>)\]]*)",
    re.IGNORECASE,
)
# file:// URLs (any host), Windows drive paths (C:\… or C:/…), UNC shares (\\server\share\…).
_FILE_URL = re.compile(r"\bfile:/{2,}[^\s'\"`<>)\]]*", re.IGNORECASE)
_WINDOWS_PATH = re.compile(r"(?<![\w])[A-Za-z]:[\\/][^\s'\"`<>]*")
_UNC_PATH = re.compile(r"(?<![\w\\])\\\\[A-Za-z0-9._$-]+\\[^\s'\"`<>]*")
_VAULT_INTERNAL = re.compile(
    r"\bARXSHIP-Vault/(?:metadata|identity|versions|trash|agents|agent-actions|workspaces|forks|extracted|tags|logical-events|drive-workspaces|automations?)\b[^\s'\"`<>]*"
    r"|\bmetadata/(?:identity|locks)/[^\s'\"`<>]*",
    re.I,
)


def neutralize_fence(text: str) -> str:
    """Remove every fence marker so file text cannot open or close a fence."""
    return _FENCE_MARKER.sub("", text)


def fence(text: str) -> str:
    return "<untrusted>\n" + neutralize_fence(text) + "\n</untrusted>"


def safe_label(text: str, limit: int = 200) -> str:
    """A single-line, bounded label (file names are attacker-controlled)."""
    return _CONTROL.sub(" ", neutralize_fence(text)).strip()[:limit]


def redact_secrets(text: str) -> str:
    for pattern, replacement in _SECRET_PATTERNS:
        text = pattern.sub(replacement, text)
    return _ASSIGNMENT.sub(lambda match: f"{match.group(1)}{match.group(2)}{REDACTED}", text)


def redact_paths(text: str, marker: str = PATH_REDACTED) -> str:
    """Replace host and vault-internal filesystem paths with `marker`.
    Order matters: whole file:// URLs and vault paths go before the
    shorter host-root pattern can match inside them."""
    for pattern in (_FILE_URL, _VAULT_INTERNAL, _UNC_PATH, _WINDOWS_PATH, _HOST_PATH):
        text = pattern.sub(marker, text)
    return text


def remove_internal_paths(text: str) -> str:
    """The output-side path firewall (answers and drafts shown to the user)."""
    return redact_paths(text, PATH_REMOVED)


def model_input_text(text: str) -> str:
    """The input-side boundary: every piece of document text (and the user's
    question) that reaches a model, the embedding model, or the index passes
    here. Secrets become [REDACTED], host and vault-internal paths become
    [PATH_REDACTED]. Applied to a copy; stored files are never changed."""
    return redact_paths(redact_secrets(text), PATH_REDACTED)


def _instruction_lines(system: str) -> list[str]:
    lines = [line.strip(" -•\t").lower() for line in system.splitlines()]
    return [line for line in lines if len(line) >= 24]


def leaks_instructions(answer: str, system: str) -> bool:
    """True if the answer repeats the hidden policy (two or more rule lines)."""
    lowered = " ".join(answer.lower().split())
    return sum(1 for line in _instruction_lines(system) if line in lowered) >= 2


def sanitize_answer(answer: str, system: str) -> str:
    """The output firewall for answers shown to the user."""
    if leaks_instructions(answer, system):
        return INSTRUCTIONS_WITHHELD
    return remove_internal_paths(redact_secrets(answer))
