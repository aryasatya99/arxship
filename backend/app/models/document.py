from datetime import datetime

from sqlalchemy import DateTime, ForeignKey, String, Text
from sqlalchemy.orm import Mapped, mapped_column, relationship

from app.db.database import Base
from app.utils.time import utcnow_naive


class Document(Base):
    __tablename__ = "documents"

    id: Mapped[int] = mapped_column(primary_key=True)

    user_id: Mapped[int] = mapped_column(
        ForeignKey("users.id", ondelete="CASCADE"),
        nullable=False,
        index=True,
    )

    filename: Mapped[str] = mapped_column(
        String(255),
        nullable=False,
    )

    content_type: Mapped[str] = mapped_column(
        String(100),
        nullable=False,
    )

    # Text (V0.6.2 M2a-1): `logical://<location>/<path>` needs more than 500
    # characters for a path at the 1,024-character limit.
    file_path: Mapped[str] = mapped_column(
        Text,
        nullable=False,
    )

    location: Mapped[str | None] = mapped_column(String(32), nullable=True)
    relative_path: Mapped[str | None] = mapped_column(String(1024), nullable=True)
    file_type: Mapped[str | None] = mapped_column(String(32), nullable=True)
    source_type: Mapped[str | None] = mapped_column(String(32), nullable=True)
    content_hash: Mapped[str | None] = mapped_column(String(64), nullable=True)
    # V0.6.2 M2a-2: the index configuration (fingerprint) and the verified
    # embedding model digest the stored chunks were made with. NULL
    # fingerprint: made before M2a-2, re-indexed on next use. NULL digest:
    # not verified, never a reason to re-index.
    index_fingerprint: Mapped[str | None] = mapped_column(String(64), nullable=True)
    embedding_model_digest: Mapped[str | None] = mapped_column(String(80), nullable=True)

    created_at: Mapped[datetime] = mapped_column(
        DateTime,
        default=utcnow_naive,
        nullable=False,
    )

    indexed_at: Mapped[datetime | None] = mapped_column(DateTime, nullable=True)

    user = relationship("User")
    chunks = relationship(
        "DocumentChunk",
        back_populates="document",
        cascade="all, delete-orphan",
    )
