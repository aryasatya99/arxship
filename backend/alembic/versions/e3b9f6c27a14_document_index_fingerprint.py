"""documents.index_fingerprint and documents.embedding_model_digest (V0.6.2 M2a-2).

Two nullable columns. Existing rows are not filled in: their configuration
cannot be proven, so a NULL fingerprint makes the document re-index the
next time it is asked about (lazy re-indexing). No stored value changes.

Downgrade removes both columns. Documents and chunks are untouched; after a
later upgrade every fingerprint is NULL again and documents re-index lazily.

Revision ID: e3b9f6c27a14
Revises: c6e2d8a41f75
"""

from typing import Sequence, Union

import sqlalchemy as sa
from alembic import op

revision: str = "e3b9f6c27a14"
down_revision: Union[str, Sequence[str], None] = "c6e2d8a41f75"
branch_labels: Union[str, Sequence[str], None] = None
depends_on: Union[str, Sequence[str], None] = None


def upgrade() -> None:
    op.add_column("documents", sa.Column("index_fingerprint", sa.String(length=64), nullable=True))
    op.add_column("documents", sa.Column("embedding_model_digest", sa.String(length=80), nullable=True))


def downgrade() -> None:
    op.drop_column("documents", "embedding_model_digest")
    op.drop_column("documents", "index_fingerprint")
