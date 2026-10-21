"""documents.file_path is TEXT (V0.6.2 M2a-1).

`file_path` holds `logical://<location>/<path>`. At the 1,024-character
logical path limit that needs more than the old VARCHAR(500), so long paths
failed to index. VARCHAR to TEXT changes no stored value.

Downgrade restores VARCHAR(500) only when every stored value fits. If any
is longer it stops with an error and changes nothing: values are never cut
or removed to make it fit.

Revision ID: c6e2d8a41f75
Revises: b7d2f4a9c1e3
"""

from typing import Sequence, Union

import sqlalchemy as sa
from alembic import op

revision: str = "c6e2d8a41f75"
down_revision: Union[str, Sequence[str], None] = "b7d2f4a9c1e3"
branch_labels: Union[str, Sequence[str], None] = None
depends_on: Union[str, Sequence[str], None] = None

OLD_LIMIT = 500


def upgrade() -> None:
    op.alter_column(
        "documents",
        "file_path",
        existing_type=sa.String(length=OLD_LIMIT),
        type_=sa.Text(),
        existing_nullable=False,
    )


def downgrade() -> None:
    # Checked in the same transaction as the change. Writers that commit a
    # longer value after the check make the ALTER itself fail, which also
    # changes nothing.
    too_long = op.get_bind().execute(
        sa.text("SELECT count(*) FROM documents WHERE length(file_path) > :limit"),
        {"limit": OLD_LIMIT},
    ).scalar()
    if too_long:
        raise RuntimeError(
            f"Cannot downgrade: {too_long} documents.file_path value(s) are longer than "
            f"{OLD_LIMIT} characters. Nothing was changed."
        )
    op.alter_column(
        "documents",
        "file_path",
        existing_type=sa.Text(),
        type_=sa.String(length=OLD_LIMIT),
        existing_nullable=False,
    )
