"""BUG-6: timestamps are UTC naive without the deprecated datetime.utcnow.

The columns are `timestamp without time zone` holding UTC, so the value stays
naive UTC; only the deprecated call goes. Defaults are called with
DeprecationWarning as an error. No rows are written.
"""

import test_guard as _guard  # first: refuses any database but the test one

import warnings
from datetime import datetime, timedelta, timezone
from pathlib import Path

from app.models.conversation import Conversation
from app.models.document import Document
from app.models.document_chunk import DocumentChunk
from app.models.message import Message
from app.models.user import User


def test_column_defaults_are_naive_utc_without_deprecation():
    for model in (User, Conversation, Message, Document, DocumentChunk):
        default = model.__table__.c.created_at.default
        with warnings.catch_warnings():
            warnings.simplefilter("error", DeprecationWarning)
            value = default.arg(None)
        assert value.tzinfo is None, model
        now = datetime.now(timezone.utc).replace(tzinfo=None)
        assert abs(now - value) < timedelta(seconds=5), (model, value, now)


def test_app_no_longer_calls_utcnow():
    app = Path(__file__).resolve().parent / "app"
    found = [str(p) for p in app.rglob("*.py") if "utcnow" in p.read_text().replace("utcnow_naive", "")]
    assert not found, found


TESTS = [value for name, value in globals().items() if name.startswith("test_")]
for test in TESTS:
    test()
    print(f"ok {test.__name__}")
print(f"{len(TESTS)} passed")
