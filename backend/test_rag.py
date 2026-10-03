import asyncio

from app.db.database import SessionLocal
from app.services.rag_service import search_documents


async def main():
    db = SessionLocal()

    try:
        query = "Teknologi database apa yang digunakan VFS AI?"

        results = await search_documents(
            db=db,
            user_id=1,
            query=query,
            limit=3,
        )

        print(f"Query: {query}")
        print(f"Results: {len(results)}")

        for result in results:
            print("\n--- RESULT ---")
            print("Chunk ID:", result["chunk_id"])
            print("Document ID:", result["document_id"])
            print("Distance:", result["distance"])
            print("Content:")
            print(result["content"])

    finally:
        db.close()


if __name__ == "__main__":
    asyncio.run(main())
