"""logical rag metadata

Revision ID: c4a91e2b7d08
Revises: 56ba24bc5bf6
Create Date: 2026-10-03 10:40:00.000000

"""
from typing import Sequence, Union

from alembic import op
import sqlalchemy as sa


revision: str = "c4a91e2b7d08"
down_revision: Union[str, Sequence[str], None] = "56ba24bc5bf6"
branch_labels: Union[str, Sequence[str], None] = None
depends_on: Union[str, Sequence[str], None] = None


def upgrade() -> None:
    op.add_column("documents", sa.Column("location", sa.String(length=32), nullable=True))
    op.add_column("documents", sa.Column("relative_path", sa.String(length=1024), nullable=True))
    op.add_column("documents", sa.Column("file_type", sa.String(length=32), nullable=True))
    op.add_column("documents", sa.Column("source_type", sa.String(length=32), nullable=True))
    op.add_column("documents", sa.Column("content_hash", sa.String(length=64), nullable=True))
    op.add_column("documents", sa.Column("indexed_at", sa.DateTime(), nullable=True))
    op.create_index(
        "ix_documents_user_location_path",
        "documents",
        ["user_id", "location", "relative_path"],
        unique=False,
    )


def downgrade() -> None:
    op.drop_index("ix_documents_user_location_path", table_name="documents")
    op.drop_column("documents", "indexed_at")
    op.drop_column("documents", "content_hash")
    op.drop_column("documents", "source_type")
    op.drop_column("documents", "file_type")
    op.drop_column("documents", "relative_path")
    op.drop_column("documents", "location")
