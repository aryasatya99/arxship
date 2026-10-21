"""storage provider catalog

Revision ID: f1a6c3e20d49
Revises: e9f5b2d10c38
Create Date: 2026-10-03 21:10:00.000000

"""
from typing import Sequence, Union

from alembic import op
import sqlalchemy as sa


revision: str = "f1a6c3e20d49"
down_revision: Union[str, Sequence[str], None] = "e9f5b2d10c38"
branch_labels: Union[str, Sequence[str], None] = None
depends_on: Union[str, Sequence[str], None] = None


def upgrade() -> None:
    op.create_table(
        "remote_storage_providers",
        sa.Column("provider_id", sa.String(length=32), nullable=False),
        sa.Column("kind", sa.String(length=16), nullable=False),
        sa.Column("config_ref", sa.String(length=64), nullable=False),
        sa.Column("created_unix", sa.Integer(), nullable=False),
        sa.PrimaryKeyConstraint("provider_id"),
    )
    op.execute(
        "INSERT INTO remote_storage_providers (provider_id, kind, config_ref, created_unix) "
        "VALUES ('prv_local', 'local', 'local', 0)"
    )
    op.add_column(
        "remote_drives",
        sa.Column("provider_id", sa.String(length=32), nullable=False, server_default="prv_local"),
    )


def downgrade() -> None:
    op.drop_column("remote_drives", "provider_id")
    op.drop_table("remote_storage_providers")
