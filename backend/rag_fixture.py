"""Test-only: synthetic DB users and logical sources, removed by cleanup()."""

import test_guard as _guard  # first: refuses any database but the test one

import secrets

from sqlalchemy import text

from app.db.database import SessionLocal, engine
from app.models import User
from app.services.document_service import index_logical_sources
from app.services.rag_scope import LogicalSource, normalize_context

RUN = secrets.token_hex(4)
EMAILS = []


def user(label):
    db = SessionLocal()
    try:
        email = f"pr_{secrets.token_hex(8)}@principal.arxship"
        EMAILS.append(email)
        record = User(email=email, name=f"{label}-{RUN}")
        db.add(record)
        db.commit()
        return record.id
    finally:
        db.close()


def source(path, body, location="drive"):
    return LogicalSource(location=location, relative_path=path, filename=path.split("/")[-1],
                         file_type="txt", source_type="plain_text", text=body)


async def index(user_id, path, body, location="drive"):
    db = SessionLocal()
    try:
        context = normalize_context("file", location, path)
        await index_logical_sources(db=db, user_id=user_id, context=context, sources=[source(path, body, location)])
    finally:
        db.close()


def chunks(user_id, path):
    with engine.connect() as connection:
        return "\n".join(row[0] for row in connection.execute(text(
            "SELECT c.content FROM document_chunks c JOIN documents d ON d.id = c.document_id "
            "WHERE d.user_id = :u AND d.relative_path = :p"), {"u": user_id, "p": path}))


def cleanup():
    with engine.begin() as connection:
        ids = [row[0] for row in connection.execute(text("SELECT id FROM users WHERE email = ANY(:e)"), {"e": EMAILS})]
        if ids:
            connection.execute(text(
                "DELETE FROM document_chunks WHERE document_id IN (SELECT id FROM documents WHERE user_id = ANY(:ids))"), {"ids": ids})
            connection.execute(text("DELETE FROM documents WHERE user_id = ANY(:ids)"), {"ids": ids})
            connection.execute(text("DELETE FROM users WHERE id = ANY(:ids)"), {"ids": ids})
