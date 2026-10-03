from fastapi import Depends, FastAPI, HTTPException
from fastapi.middleware.cors import CORSMiddleware
from pydantic import BaseModel
from sqlalchemy.orm import Session

from app.db.database import get_db
from app.routes.documents import router as documents_router
from app.services.chat_service import process_chat
from app.services.rag_service import answer_with_rag

app = FastAPI(title="ARXSHIP API")

app.add_middleware(
    CORSMiddleware,
    allow_origins=[
        "http://localhost:1420",
        "http://127.0.0.1:1420",
        "tauri://localhost",
    ],
    allow_credentials=True,
    allow_methods=["*"],
    allow_headers=["*"],
)

app.include_router(documents_router)


class ChatRequest(BaseModel):
    email: str
    prompt: str
    conversation_id: int | None = None
    use_rag: bool = False


@app.get("/")
def root():
    return {
        "service": "ARXSHIP",
        "status": "online",
        "model": "qwen3:4b",
    }


@app.post("/chat")
async def chat(
    request: ChatRequest,
    db: Session = Depends(get_db),
):
    try:
        if request.use_rag:
            user = (
                db.query(__import__("app.models", fromlist=["User"]).User)
                .filter(
                    __import__("app.models", fromlist=["User"]).User.email
                    == request.email
                )
                .first()
            )

            if not user:
                raise HTTPException(
                    status_code=404,
                    detail="User not found",
                )

            result = await answer_with_rag(
                db=db,
                user_id=user.id,
                query=request.prompt,
                limit=3,
            )

            return {
                "user_id": user.id,
                "response": result["answer"],
                "sources": result["sources"],
            }

        return await process_chat(
            db=db,
            email=request.email,
            prompt=request.prompt,
            conversation_id=request.conversation_id,
        )

    except ValueError as e:
        raise HTTPException(
            status_code=404,
            detail=str(e),
        )

    except HTTPException:
        raise

    except Exception as e:
        db.rollback()
        raise HTTPException(
            status_code=500,
            detail=str(e),
        )
