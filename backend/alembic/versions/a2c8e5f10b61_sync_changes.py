"""sync change feed

Revision ID: a2c8e5f10b61
Revises: f1a6c3e20d49
Create Date: 2026-10-03 23:15:00.000000

"""
from typing import Sequence, Union

from alembic import op
import sqlalchemy as sa


revision: str = "a2c8e5f10b61"
down_revision: Union[str, Sequence[str], None] = "f1a6c3e20d49"
branch_labels: Union[str, Sequence[str], None] = None
depends_on: Union[str, Sequence[str], None] = None


def upgrade() -> None:
    op.create_table(
        "remote_sync_changes",
        sa.Column("id", sa.Integer(), autoincrement=True, nullable=False),
        sa.Column("drive_id", sa.String(length=32), nullable=False),
        sa.Column("actor_user_id", sa.String(length=32), nullable=False),
        sa.Column("actor_kind", sa.String(length=16), nullable=False),
        sa.Column("operation_id", sa.String(length=80), nullable=False),
        sa.Column("mutation", sa.String(length=32), nullable=False),
        sa.Column("resource_id", sa.String(length=32), nullable=False),
        sa.Column("resource_kind", sa.String(length=16), nullable=False),
        sa.Column("logical_path", sa.String(length=1024), nullable=False),
        sa.Column("version_id", sa.String(length=32), nullable=True),
        sa.Column("generation_before", sa.String(length=32), nullable=False),
        sa.Column("generation_after", sa.String(length=32), nullable=False),
        sa.Column("created_unix", sa.Integer(), nullable=False),
        sa.Column("request_id", sa.String(length=32), nullable=False),
        sa.PrimaryKeyConstraint("id"),
        sa.UniqueConstraint("operation_id"),
    )
    op.create_index("ix_remote_sync_changes_drive_id", "remote_sync_changes", ["drive_id"])


def downgrade() -> None:
    op.drop_index("ix_remote_sync_changes_drive_id", table_name="remote_sync_changes")
    op.drop_table("remote_sync_changes")
