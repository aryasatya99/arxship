from sqlalchemy import select
from sqlalchemy.orm import Session

from app.models import DocumentChunk
from app.services.embedding_service import create_embedding


async def search_documents(
    db: Session,
    user_id: int,
    query: str,
    limit: int = 5,
):
    query_embedding = await create_embedding(query)

    distance = DocumentChunk.embedding.cosine_distance(
        query_embedding
    )

    statement = (
        select(
            DocumentChunk,
            distance.label("distance"),
        )
        .join(DocumentChunk.document)
        .where(
            DocumentChunk.document.has(user_id=user_id)
        )
        .order_by(distance)
        .limit(limit)
    )

    results = db.execute(statement).all()

    return [
        {
            "chunk_id": chunk.id,
            "document_id": chunk.document_id,
            "content": chunk.content,
            "distance": float(distance_value),
        }
        for chunk, distance_value in results
    ]


async def answer_with_rag(
    db: Session,
    user_id: int,
    query: str,
    limit: int = 5,
):
    results = await search_documents(
        db=db,
        user_id=user_id,
        query=query,
        limit=limit,
    )

    if not results:
        return {
            "answer": "Saya tidak menemukan informasi yang relevan di knowledge base.",
            "sources": [],
        }

    context_parts = []

    for index, result in enumerate(results, start=1):
        context_parts.append(
            f"[Source {index}]\n{result['content']}"
        )

    context = "\n\n".join(context_parts)

    prompt = f"""
You are ARXSHIP, an AI assistant that answers questions using the provided knowledge base.

Rules:
- Answer using the provided context.
- Do not invent facts that are not supported by the context.
- If the context does not contain enough information, say so.
- Answer clearly and concisely.
- Mention the relevant source number when useful.

KNOWLEDGE BASE:
{context}

USER QUESTION:
{query}

ANSWER:
"""

    import httpx

    async with httpx.AsyncClient(timeout=120) as client:
        response = await client.post(
            "http://localhost:11434/api/generate",
            json={
                "model": "qwen3:4b",
                "prompt": prompt,
                "stream": False,
            },
        )

    response.raise_for_status()

    data = response.json()

    return {
        "answer": data["response"],
        "sources": [
            {
                "document_id": result["document_id"],
                "chunk_id": result["chunk_id"],
                "distance": result["distance"],
            }
            for result in results
        ],
    }
