import os
from pathlib import Path

from sqlalchemy import create_engine
from sqlalchemy.orm import DeclarativeBase, sessionmaker

# Credentials come from the environment or the git-ignored .env at the
# repository root. Nothing secret lives in source control.
ENV_FILE = Path(__file__).resolve().parents[3] / ".env"


def optional_env_setting(name: str) -> str:
    """A setting from the environment or the git-ignored .env, or "" if unset."""
    value = os.environ.get(name, "").strip()
    if value:
        return value

    # Test processes (backend/test_guard.py) never read .env.
    if ENV_FILE.is_file() and os.environ.get("ARXSHIP_NO_DOTENV") != "1":
        for line in ENV_FILE.read_text(encoding="utf-8").splitlines():
            key, sep, raw = line.partition("=")
            if sep and key.strip() == name and not line.lstrip().startswith("#"):
                return raw.strip().strip('"').strip("'")

    return ""


def env_setting(name: str) -> str:
    value = optional_env_setting(name)
    if value:
        return value

    raise RuntimeError(f"{name} is not set. Copy .env.example to .env and fill it in.")


# Runtime uses the least-privilege application role, never the superuser.
DATABASE_URL = env_setting("DATABASE_URL")

engine = create_engine(
    DATABASE_URL,
    pool_pre_ping=True,
)

SessionLocal = sessionmaker(
    bind=engine,
    autoflush=False,
    autocommit=False,
)


class Base(DeclarativeBase):
    pass


def get_db():
    db = SessionLocal()
    try:
        yield db
    finally:
        db.close()

