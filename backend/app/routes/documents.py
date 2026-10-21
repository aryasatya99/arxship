"""Index a document's text for the signed-in principal's own Ask scope.

The authenticated ARXSHIP session decides whose index changes; a client
email or owner field is not accepted. The target is a logical location and
path, validated like every Ask source; no host path is accepted or kept.
Text passes the same redaction boundary as every indexed chunk.
"""

import tempfile
from pathlib import Path

from fastapi import APIRouter, Depends, File, Form, HTTPException, UploadFile
from sqlalchemy.orm import Session

from app.db.database import get_db
from app.services.ai_providers.base import ProviderError
from app.services.arxship_session import Principal, principal_user, require_session
from app.services.failure_log import log_failure
from app.services.document_service import index_logical_sources
from app.services.file_parser import extract_text_from_file
from app.services.rag_scope import LogicalSource, ScopeError, normalize_context, validate_source

router = APIRouter(prefix="/documents", tags=["documents"], include_in_schema=False)

MAX_UPLOAD_BYTES = 10 * 1024 * 1024

# Extension -> the one content type accepted with it.
ALLOWED_TYPES = {
    ".txt": "text/plain",
    ".pdf": "application/pdf",
    ".docx": "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
}

UNSUPPORTED = "Use a TXT, PDF, or DOCX file."


async def _read_limited(file: UploadFile) -> bytes:
    data = await file.read(MAX_UPLOAD_BYTES + 1)
    if len(data) > MAX_UPLOAD_BYTES:
        raise HTTPException(status_code=413, detail="The file is too large.")
    return data


@router.post("/upload")
async def upload_document(
    location: str = Form(...),
    relative_path: str = Form(...),
    file: UploadFile = File(...),
    principal: Principal = Depends(require_session),
    db: Session = Depends(get_db),
):
    try:
        context = normalize_context("file", location, relative_path)
    except ScopeError as error:
        raise HTTPException(status_code=400, detail=str(error)) from error

    name = context.relative_path.rsplit("/", 1)[-1]
    extension = Path(name).suffix.lower()
    if ALLOWED_TYPES.get(extension) != (file.content_type or ""):
        raise HTTPException(status_code=400, detail=UNSUPPORTED)

    content = await _read_limited(file)

    # Parsed from a private temporary file that is always removed: uploaded
    # bytes are never kept on the server.
    with tempfile.TemporaryDirectory(prefix="arxship-upload-") as scratch:
        temporary = Path(scratch) / f"upload{extension}"
        temporary.write_bytes(content)
        try:
            text = extract_text_from_file(str(temporary), ALLOWED_TYPES[extension])
        except Exception as error:
            raise HTTPException(status_code=400, detail="The file could not be read.") from error

    if not text.strip():
        raise HTTPException(status_code=400, detail="No readable text was found in the file.")

    try:
        source = validate_source(
            LogicalSource(
                location=context.location,
                relative_path=context.relative_path,
                filename=name,
                file_type=extension.lstrip("."),
                source_type="extracted_text" if extension != ".txt" else "plain_text",
                text=text,
            ),
            context,
        )
        user = principal_user(db, principal)
        indexed = await index_logical_sources(db=db, user_id=user.id, context=context, sources=[source])
    except ScopeError as error:
        db.rollback()
        raise HTTPException(status_code=400, detail=str(error)) from error
    except HTTPException:
        raise
    except ProviderError as error:
        # The embedder is down or unusable: the same 503 and fixed message as
        # Ask. Nothing was published (a document is stored only complete).
        db.rollback()
        log_failure("POST /documents/upload", 503, error)
        raise HTTPException(status_code=503, detail=str(error)) from error
    except Exception as error:
        db.rollback()
        log_failure("POST /documents/upload", 500, error)
        raise HTTPException(status_code=500, detail="The document could not be indexed.") from error

    return {
        "status": "indexed",
        "location": context.location,
        "relative_path": context.relative_path,
        "indexed": indexed,
    }
