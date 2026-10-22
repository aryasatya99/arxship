import test_guard as _guard  # first: refuses any database but the test one
_guard.require_ollama("nomic-embed-text")

import asyncio

from app.services.document_service import chunk_text
from app.services.embedding_service import create_embedding


async def main():
    text = (
        "VFS AI adalah platform AI untuk memahami dokumen "
        "dan mencari pengetahuan. "
    ) * 20

    chunks = chunk_text(text)

    embedding = await create_embedding(chunks[0])

    print("Chunks:", len(chunks))
    print("Embedding dimensions:", len(embedding))
    print("First 5 values:", embedding[:5])


if __name__ == "__main__":
    asyncio.run(main())
