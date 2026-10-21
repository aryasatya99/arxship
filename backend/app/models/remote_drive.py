"""Remote Drive metadata. File bytes are not stored in these tables."""

from sqlalchemy import ForeignKey, Integer, String, Text, UniqueConstraint
from sqlalchemy.orm import Mapped, mapped_column

from app.db.database import Base


class RemoteUser(Base):
    __tablename__ = "remote_users"

    user_id: Mapped[str] = mapped_column(String(32), primary_key=True)
    username: Mapped[str] = mapped_column(String(32), unique=True, nullable=False)
    password_hash: Mapped[str] = mapped_column(String(512), nullable=False)
    created_unix: Mapped[int] = mapped_column(Integer, nullable=False)


class RemoteSession(Base):
    __tablename__ = "remote_sessions"

    session_id: Mapped[str] = mapped_column(String(80), primary_key=True)
    user_id: Mapped[str] = mapped_column(
        ForeignKey("remote_users.user_id"),
        nullable=False,
        index=True,
    )
    expires_unix: Mapped[int] = mapped_column(Integer, nullable=False)
    created_unix: Mapped[int] = mapped_column(Integer, nullable=False)


class RemoteDrive(Base):
    __tablename__ = "remote_drives"

    drive_id: Mapped[str] = mapped_column(String(32), primary_key=True)
    owner_user_id: Mapped[str] = mapped_column(
        ForeignKey("remote_users.user_id"),
        nullable=False,
        index=True,
    )
    name: Mapped[str] = mapped_column(String(64), nullable=False, default="ARXSHIP Drive")
    provider_id: Mapped[str] = mapped_column(String(32), nullable=False, default="prv_local")
    generation: Mapped[str] = mapped_column(String(32), nullable=False)
    created_unix: Mapped[int] = mapped_column(Integer, nullable=False)
    updated_unix: Mapped[int] = mapped_column(Integer, nullable=False)


class RemoteEntry(Base):
    __tablename__ = "remote_entries"
    __table_args__ = (UniqueConstraint("drive_id", "logical_path"),)

    entry_id: Mapped[str] = mapped_column(String(32), primary_key=True)
    drive_id: Mapped[str] = mapped_column(
        ForeignKey("remote_drives.drive_id"),
        nullable=False,
        index=True,
    )
    kind: Mapped[str] = mapped_column(String(16), nullable=False)
    logical_path: Mapped[str] = mapped_column(String(1024), nullable=False)
    content_hash: Mapped[str | None] = mapped_column(String(64), nullable=True)
    size_bytes: Mapped[int] = mapped_column(Integer, nullable=False, default=0)
    version_id: Mapped[str | None] = mapped_column(String(32), nullable=True)
    created_unix: Mapped[int] = mapped_column(Integer, nullable=False)
    updated_unix: Mapped[int] = mapped_column(Integer, nullable=False)


class RemoteVersion(Base):
    __tablename__ = "remote_versions"

    version_id: Mapped[str] = mapped_column(String(32), primary_key=True)
    drive_id: Mapped[str] = mapped_column(
        ForeignKey("remote_drives.drive_id"),
        nullable=False,
        index=True,
    )
    file_id: Mapped[str] = mapped_column(String(32), nullable=False, index=True)
    logical_path: Mapped[str] = mapped_column(String(1024), nullable=False)
    content_hash: Mapped[str] = mapped_column(String(64), nullable=False)
    size_bytes: Mapped[int] = mapped_column(Integer, nullable=False)
    created_unix: Mapped[int] = mapped_column(Integer, nullable=False)
    restored_from: Mapped[str | None] = mapped_column(String(32), nullable=True)


class RemoteOperation(Base):
    __tablename__ = "remote_operations"

    operation_id: Mapped[str] = mapped_column(String(80), primary_key=True)
    user_id: Mapped[str] = mapped_column(String(32), nullable=False)
    drive_id: Mapped[str] = mapped_column(String(32), nullable=False)
    body_hash: Mapped[str] = mapped_column(String(64), nullable=False)
    status_code: Mapped[int] = mapped_column(Integer, nullable=False)
    response_json: Mapped[str] = mapped_column(Text, nullable=False)
    created_unix: Mapped[int] = mapped_column(Integer, nullable=False)


class RemoteAuthAttempt(Base):
    __tablename__ = "remote_auth_attempts"

    username_hash: Mapped[str] = mapped_column(String(64), primary_key=True)
    failures: Mapped[int] = mapped_column(Integer, nullable=False, default=0)
    window_started_unix: Mapped[int] = mapped_column(Integer, nullable=False)
    blocked_until_unix: Mapped[int] = mapped_column(Integer, nullable=False, default=0)


class RemoteStorageProvider(Base):
    """Non-secret provider catalog. Credentials are not columns in this table."""

    __tablename__ = "remote_storage_providers"

    provider_id: Mapped[str] = mapped_column(String(32), primary_key=True)
    kind: Mapped[str] = mapped_column(String(16), nullable=False)
    config_ref: Mapped[str] = mapped_column(String(64), nullable=False)
    created_unix: Mapped[int] = mapped_column(Integer, nullable=False)


class RemoteAuditEvent(Base):
    __tablename__ = "remote_audit_events"

    id: Mapped[int] = mapped_column(Integer, primary_key=True, autoincrement=True)
    created_unix: Mapped[int] = mapped_column(Integer, nullable=False)
    event: Mapped[str] = mapped_column(String(64), nullable=False)
    user_id: Mapped[str] = mapped_column(String(32), nullable=False)
    request_id: Mapped[str] = mapped_column(String(32), nullable=False, default="")
    resource: Mapped[str] = mapped_column(String(256), nullable=False, default="")


class RemoteSyncChange(Base):
    """One applied Drive mutation. File bytes stay in the storage provider."""

    __tablename__ = "remote_sync_changes"

    id: Mapped[int] = mapped_column(Integer, primary_key=True, autoincrement=True)
    drive_id: Mapped[str] = mapped_column(String(32), nullable=False, index=True)
    actor_user_id: Mapped[str] = mapped_column(String(32), nullable=False)
    actor_kind: Mapped[str] = mapped_column(String(16), nullable=False)
    operation_id: Mapped[str] = mapped_column(String(80), nullable=False, unique=True)
    mutation: Mapped[str] = mapped_column(String(32), nullable=False)
    resource_id: Mapped[str] = mapped_column(String(32), nullable=False)
    resource_kind: Mapped[str] = mapped_column(String(16), nullable=False)
    logical_path: Mapped[str] = mapped_column(String(1024), nullable=False)
    version_id: Mapped[str | None] = mapped_column(String(32), nullable=True)
    generation_before: Mapped[str] = mapped_column(String(32), nullable=False)
    generation_after: Mapped[str] = mapped_column(String(32), nullable=False)
    created_unix: Mapped[int] = mapped_column(Integer, nullable=False)
    request_id: Mapped[str] = mapped_column(String(32), nullable=False, default="")


REMOTE_TABLES = [
    RemoteUser.__table__,
    RemoteSession.__table__,
    RemoteDrive.__table__,
    RemoteEntry.__table__,
    RemoteVersion.__table__,
    RemoteOperation.__table__,
    RemoteAuthAttempt.__table__,
    RemoteStorageProvider.__table__,
    RemoteAuditEvent.__table__,
    RemoteSyncChange.__table__,
]
