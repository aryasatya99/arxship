import asyncio

from app.db.database import SessionLocal
from app.services.document_service import ingest_document


async def main():
    db = SessionLocal()

    try:
        text = """
VFS AI adalah platform perangkat lunak AI lokal.
Platform ini membantu pengguna memahami dokumen,
mencari pengetahuan, melakukan analisis data,
dan mengotomatisasi workflow.

VFS AI menggunakan FastAPI sebagai backend,
PostgreSQL sebagai database,
Redis untuk caching,
dan Ollama dengan Qwen3 sebagai AI engine.
"""

        result = await ingest_document(
            db=db,
            user_id=1,
            filename="vfs-ai-test.txt",
            content_type="text/plain",
            file_path="test/vfs-ai-test.txt",
            text=text,
        )

        print("Ingestion berhasil:")
        print(result)

    finally:
        db.close()


if __name__ == "__main__":
    asyncio.run(main())
