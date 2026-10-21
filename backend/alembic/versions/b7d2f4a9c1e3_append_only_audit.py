"""Audit events are append-only for the runtime role.

The API role (ARXSHIP_DB_APP_USER) keeps INSERT and SELECT on
remote_audit_events and loses UPDATE, DELETE, and TRUNCATE. Migrations,
which run as the owner role, are unaffected. No rows change.

Revision ID: b7d2f4a9c1e3
Revises: a2c8e5f10b61
"""

from typing import Sequence, Union

from alembic import op
from sqlalchemy import text

from app.db.database import optional_env_setting

revision: str = "b7d2f4a9c1e3"
down_revision: Union[str, Sequence[str], None] = "a2c8e5f10b61"
branch_labels: Union[str, Sequence[str], None] = None
depends_on: Union[str, Sequence[str], None] = None


def _runtime_role() -> str | None:
    role = (optional_env_setting("ARXSHIP_DB_APP_USER") or "").strip()
    if not role:
        return None
    if not role.replace("_", "").isalnum():
        raise ValueError("ARXSHIP_DB_APP_USER is not a plain role name")
    exists = op.get_bind().execute(text("SELECT 1 FROM pg_roles WHERE rolname = :role"), {"role": role}).scalar()
    return role if exists else None


def upgrade() -> None:
    role = _runtime_role()
    if role is None or op.get_bind().dialect.name != "postgresql":
        return
    op.execute(f'REVOKE UPDATE, DELETE, TRUNCATE ON TABLE remote_audit_events FROM "{role}"')


def downgrade() -> None:
    role = _runtime_role()
    if role is None or op.get_bind().dialect.name != "postgresql":
        return
    op.execute(f'GRANT UPDATE, DELETE ON TABLE remote_audit_events TO "{role}"')
