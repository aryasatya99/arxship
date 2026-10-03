from pathlib import Path
from uuid import uuid4

from fastapi import APIRouter, Depends, File, HTTPException, UploadFile
from sqlalchemy.orm import Session

from app.db.database import get_db
from app.models import User
from app.services.document_service import ingest_document
from app.services.file_parser import extract_text_from_file

router = APIRouter(prefix="/documents", tags=["documents"])

UPLOAD_DIR = Path("storage/uploads")
UPLOAD_DIR.mkdir(parents=True, exist_ok=True)

ALLOWED_TYPES = {
    "text/plain",
    "application/pdf",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
}


@router.post("/upload")
async def upload_document(
    email: str,
    file: UploadFile = File(...),
    db: Session = Depends(get_db),
):
    if file.content_type not in ALLOWED_TYPES:
        raise HTTPException(
            status_code=400,
            detail="File type tidak didukung. Gunakan TXT, PDF, atau DOCX.",
        )

    user = (
        db.query(User)
        .filter(User.email == email)
        .first()
    )

    if not user:
        raise HTTPException(
            status_code=404,
            detail="User not found",
        )

    extension = Path(file.filename or "").suffix.lower()

    if not extension:
        raise HTTPException(
            status_code=400,
            detail="File tidak memiliki extension.",
        )

    stored_filename = f"{uuid4().hex}{extension}"
    file_path = UPLOAD_DIR / stored_filename

    content = await file.read()
    file_path.write_bytes(content)

    try:
        text = extract_text_from_file(
            str(file_path),
            file.content_type or "",
        )

        if not text.strip():
            file_path.unlink(missing_ok=True)

            raise HTTPException(
                status_code=400,
                detail="Tidak ditemukan text yang bisa dibaca dari file.",
            )

        result = await ingest_document(
            db=db,
            user_id=user.id,
            filename=file.filename or stored_filename,
            content_type=file.content_type or "application/octet-stream",
            file_path=str(file_path),
            text=text,
        )

        return {
            "status": "success",
            "message": "Document berhasil diproses.",
            **result,
        }

    except HTTPException:
        raise

    except Exception as e:
        file_path.unlink(missing_ok=True)
        db.rollback()

        raise HTTPException(
            status_code=500,
            detail=str(e),
        )
