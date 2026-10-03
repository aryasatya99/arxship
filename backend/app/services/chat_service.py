from sqlalchemy.orm import Session
import httpx

from app.models import User, Conversation, Message

OLLAMA_URL = "http://localhost:11434/api/generate"
MODEL = "qwen3:4b"

SYSTEM_PROMPT = """
You are ARXSHIP, the local AI engine of the VFS startup.

VFS is an AI software platform, not Virtual File System.

Your job is to assist users with:
- AI-powered workflows
- document understanding
- knowledge retrieval
- automation
- productivity
- data analysis

Be accurate, concise, and transparent.
If you don't know something, say so.
"""


async def process_chat(
    db: Session,
    email: str,
    prompt: str,
    conversation_id: int | None = None,
):
    # Find or create user
    user = db.query(User).filter(User.email == email).first()

    if not user:
        user = User(email=email)
        db.add(user)
        db.commit()
        db.refresh(user)

    # Find existing conversation or create a new one
    if conversation_id:
        conversation = (
            db.query(Conversation)
            .filter(
                Conversation.id == conversation_id,
                Conversation.user_id == user.id,
            )
            .first()
        )

        if not conversation:
            raise ValueError("Conversation not found")
    else:
        conversation = Conversation(
            user_id=user.id,
            title=prompt[:80],
        )
        db.add(conversation)
        db.commit()
        db.refresh(conversation)

    # Get previous conversation history
    history = (
        db.query(Message)
        .filter(Message.conversation_id == conversation.id)
        .order_by(Message.created_at.asc(), Message.id.asc())
        .all()
    )

    # Build prompt with conversation history
    messages_text = SYSTEM_PROMPT.strip() + "\n\n"

    for message in history:
        if message.role == "user":
            messages_text += f"USER:\n{message.content}\n\n"
        elif message.role == "assistant":
            messages_text += f"ARXSHIP:\n{message.content}\n\n"

    messages_text += f"USER:\n{prompt}\n\nARXSHIP:\n"

    # Save user message
    user_message = Message(
        conversation_id=conversation.id,
        role="user",
        content=prompt,
    )
    db.add(user_message)
    db.commit()

    # Call Ollama
    async with httpx.AsyncClient(timeout=120) as client:
        response = await client.post(
            OLLAMA_URL,
            json={
                "model": MODEL,
                "prompt": messages_text,
                "stream": False,
            },
        )

    response.raise_for_status()

    data = response.json()
    ai_response = data["response"]

    # Save AI response
    assistant_message = Message(
        conversation_id=conversation.id,
        role="assistant",
        content=ai_response,
    )
    db.add(assistant_message)
    db.commit()

    return {
        "conversation_id": conversation.id,
        "user_id": user.id,
        "response": ai_response,
    }
