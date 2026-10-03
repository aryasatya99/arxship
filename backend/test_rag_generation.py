import asyncio

from app.db.database import SessionLocal
from app.services.rag_service import answer_with_rag


async def main():
    db = SessionLocal()

    try:
        query = "Teknologi database apa yang digunakan VFS AI?"

        result = await answer_with_rag(
            db=db,
            user_id=1,
            query=query,
            limit=3,
        )

        print("\nQUESTION:")
        print(query)

        print("\nANSWER:")
        print(result["answer"])

        print("\nSOURCES:")
        for source in result["sources"]:
            print(source)

    finally:
        db.close()


if __name__ == "__main__":
    asyncio.run(main())
