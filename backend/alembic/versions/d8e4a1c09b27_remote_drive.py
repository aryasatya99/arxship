"""remote drive metadata

Revision ID: d8e4a1c09b27
Revises: c4a91e2b7d08
Create Date: 2026-10-03 20:40:00.000000

"""
from typing import Sequence, Union

from alembic import op
import sqlalchemy as sa


revision: str = "d8e4a1c09b27"
down_revision: Union[str, Sequence[str], None] = "c4a91e2b7d08"
branch_labels: Union[str, Sequence[str], None] = None
depends_on: Union[str, Sequence[str], None] = None


def upgrade() -> None:
    op.create_table(
        "remote_users",
        sa.Column("user_id", sa.String(length=32), nullable=False),
        sa.Column("username", sa.String(length=32), nullable=False),
        sa.Column("password_hash", sa.String(length=512), nullable=False),
        sa.Column("created_unix", sa.Integer(), nullable=False),
        sa.PrimaryKeyConstraint("user_id"),
        sa.UniqueConstraint("username"),
    )
    op.create_table(
        "remote_sessions",
        sa.Column("session_id", sa.String(length=80), nullable=False),
        sa.Column("user_id", sa.String(length=32), nullable=False),
        sa.Column("expires_unix", sa.Integer(), nullable=False),
        sa.Column("created_unix", sa.Integer(), nullable=False),
        sa.ForeignKeyConstraint(["user_id"], ["remote_users.user_id"]),
        sa.PrimaryKeyConstraint("session_id"),
    )
    op.create_index("ix_remote_sessions_user_id", "remote_sessions", ["user_id"])
    op.create_table(
        "remote_drives",
        sa.Column("drive_id", sa.String(length=32), nullable=False),
        sa.Column("owner_user_id", sa.String(length=32), nullable=False),
        sa.Column("generation", sa.String(length=32), nullable=False),
        sa.Column("created_unix", sa.Integer(), nullable=False),
        sa.ForeignKeyConstraint(["owner_user_id"], ["remote_users.user_id"]),
        sa.PrimaryKeyConstraint("drive_id"),
    )
    op.create_index("ix_remote_drives_owner_user_id", "remote_drives", ["owner_user_id"])
    op.create_table(
        "remote_entries",
        sa.Column("entry_id", sa.String(length=32), nullable=False),
        sa.Column("drive_id", sa.String(length=32), nullable=False),
        sa.Column("kind", sa.String(length=16), nullable=False),
        sa.Column("logical_path", sa.String(length=1024), nullable=False),
        sa.Column("content_hash", sa.String(length=64), nullable=True),
        sa.Column("size_bytes", sa.Integer(), nullable=False),
        sa.Column("version_id", sa.String(length=32), nullable=True),
        sa.Column("created_unix", sa.Integer(), nullable=False),
        sa.Column("updated_unix", sa.Integer(), nullable=False),
        sa.ForeignKeyConstraint(["drive_id"], ["remote_drives.drive_id"]),
        sa.PrimaryKeyConstraint("entry_id"),
        sa.UniqueConstraint("drive_id", "logical_path"),
    )
    op.create_index("ix_remote_entries_drive_id", "remote_entries", ["drive_id"])
    op.create_table(
        "remote_versions",
        sa.Column("version_id", sa.String(length=32), nullable=False),
        sa.Column("drive_id", sa.String(length=32), nullable=False),
        sa.Column("file_id", sa.String(length=32), nullable=False),
        sa.Column("logical_path", sa.String(length=1024), nullable=False),
        sa.Column("content_hash", sa.String(length=64), nullable=False),
        sa.Column("size_bytes", sa.Integer(), nullable=False),
        sa.Column("created_unix", sa.Integer(), nullable=False),
        sa.Column("restored_from", sa.String(length=32), nullable=True),
        sa.ForeignKeyConstraint(["drive_id"], ["remote_drives.drive_id"]),
        sa.PrimaryKeyConstraint("version_id"),
    )
    op.create_index("ix_remote_versions_drive_id", "remote_versions", ["drive_id"])
    op.create_index("ix_remote_versions_file_id", "remote_versions", ["file_id"])
    op.create_table(
        "remote_operations",
        sa.Column("operation_id", sa.String(length=80), nullable=False),
        sa.Column("user_id", sa.String(length=32), nullable=False),
        sa.Column("drive_id", sa.String(length=32), nullable=False),
        sa.Column("body_hash", sa.String(length=64), nullable=False),
        sa.Column("status_code", sa.Integer(), nullable=False),
        sa.Column("response_json", sa.Text(), nullable=False),
        sa.Column("created_unix", sa.Integer(), nullable=False),
        sa.PrimaryKeyConstraint("operation_id"),
    )
    op.create_table(
        "remote_auth_attempts",
        sa.Column("username_hash", sa.String(length=64), nullable=False),
        sa.Column("failures", sa.Integer(), nullable=False),
        sa.Column("window_started_unix", sa.Integer(), nullable=False),
        sa.Column("blocked_until_unix", sa.Integer(), nullable=False),
        sa.PrimaryKeyConstraint("username_hash"),
    )
    op.create_table(
        "remote_audit_events",
        sa.Column("id", sa.Integer(), autoincrement=True, nullable=False),
        sa.Column("created_unix", sa.Integer(), nullable=False),
        sa.Column("event", sa.String(length=64), nullable=False),
        sa.Column("user_id", sa.String(length=32), nullable=False),
        sa.PrimaryKeyConstraint("id"),
    )


def downgrade() -> None:
    op.drop_table("remote_audit_events")
    op.drop_table("remote_auth_attempts")
    op.drop_table("remote_operations")
    op.drop_index("ix_remote_versions_file_id", table_name="remote_versions")
    op.drop_index("ix_remote_versions_drive_id", table_name="remote_versions")
    op.drop_table("remote_versions")
    op.drop_index("ix_remote_entries_drive_id", table_name="remote_entries")
    op.drop_table("remote_entries")
    op.drop_index("ix_remote_drives_owner_user_id", table_name="remote_drives")
    op.drop_table("remote_drives")
    op.drop_index("ix_remote_sessions_user_id", table_name="remote_sessions")
    op.drop_table("remote_sessions")
    op.drop_table("remote_users")
