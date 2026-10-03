from pathlib import Path

from sqlalchemy.orm import Session

from app.models import Document, DocumentChunk
from app.services.embedding_service import create_embedding


def chunk_text(
    text: str,
    chunk_size: int = 1000,
    overlap: int = 150,
) -> list[str]:
    text = text.strip()

    if not text:
        return []

    chunks = []
    start = 0

    while start < len(text):
        end = start + chunk_size
        chunk = text[start:end].strip()

        if chunk:
            chunks.append(chunk)

        if end >= len(text):
            break

        start = end - overlap

    return chunks


async def ingest_document(
    db: Session,
    user_id: int,
    filename: str,
    content_type: str,
    file_path: str,
    text: str,
):
    document = Document(
        user_id=user_id,
        filename=filename,
        content_type=content_type,
        file_path=file_path,
    )

    db.add(document)
    db.commit()
    db.refresh(document)

    chunks = chunk_text(text)

    for index, chunk in enumerate(chunks):
        embedding = await create_embedding(chunk)

        document_chunk = DocumentChunk(
            document_id=document.id,
            chunk_index=index,
            content=chunk,
            embedding=embedding,
        )

        db.add(document_chunk)

    db.commit()

    return {
        "document_id": document.id,
        "filename": document.filename,
        "chunks_created": len(chunks),
    }
