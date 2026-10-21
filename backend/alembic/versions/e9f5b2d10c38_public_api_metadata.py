"""public api drive name and request id

Revision ID: e9f5b2d10c38
Revises: d8e4a1c09b27
Create Date: 2026-10-03 21:00:00.000000

"""
from typing import Sequence, Union

from alembic import op
import sqlalchemy as sa


revision: str = "e9f5b2d10c38"
down_revision: Union[str, Sequence[str], None] = "d8e4a1c09b27"
branch_labels: Union[str, Sequence[str], None] = None
depends_on: Union[str, Sequence[str], None] = None


def upgrade() -> None:
    op.add_column(
        "remote_drives",
        sa.Column("name", sa.String(length=64), nullable=False, server_default="ARXSHIP Drive"),
    )
    op.add_column(
        "remote_drives",
        sa.Column("updated_unix", sa.Integer(), nullable=False, server_default="0"),
    )
    op.execute("UPDATE remote_drives SET updated_unix = created_unix WHERE updated_unix = 0")
    op.add_column(
        "remote_audit_events",
        sa.Column("request_id", sa.String(length=32), nullable=False, server_default=""),
    )
    op.add_column(
        "remote_audit_events",
        sa.Column("resource", sa.String(length=256), nullable=False, server_default=""),
    )


def downgrade() -> None:
    op.drop_column("remote_audit_events", "resource")
    op.drop_column("remote_audit_events", "request_id")
    op.drop_column("remote_drives", "updated_unix")
    op.drop_column("remote_drives", "name")
