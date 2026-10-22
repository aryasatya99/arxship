"""Test-only: a scratch vault with ARXSHIP session records in the format the
desktop app writes (see identity.rs SessionRecord; pinned by the Rust test
`session_record_contract_matches_the_api`). Never touches ~/ARXSHIP-Vault."""

import test_guard as _guard  # first: refuses any database but the test one

import hashlib
import json
import os
import secrets
import shutil
import tempfile
import time
from pathlib import Path


class ScratchVault:
    def __init__(self):
        self.root = Path(tempfile.mkdtemp(prefix="arxship-api-vault-"))
        self.identity = self.root / "metadata" / "identity"
        for name in ("users", "principals", "sessions"):
            (self.identity / name).mkdir(parents=True)
        self.accounts = []
        self._previous = os.environ.get("ARXSHIP_VAULT_ROOT")
        os.environ["ARXSHIP_VAULT_ROOT"] = str(self.root)

    def account(self, username: str) -> dict:
        user_id = "usr_" + secrets.token_hex(8)
        principal_id = "pr_" + secrets.token_hex(8)
        self._write("users", user_id, {
            "user_id": user_id, "username": username, "principal_id": principal_id,
            "password_hash": "$argon2id$test", "created_unix": int(time.time()),
        })
        self._write("principals", principal_id, {
            "principal_id": principal_id, "user_id": user_id, "principal_kind": "local",
        })
        account = {"user_id": user_id, "principal_id": principal_id}
        self.accounts.append(account)
        return account

    def session(self, account: dict, ttl: int = 3600) -> str:
        token = "ses_" + secrets.token_hex(32)
        key = hashlib.sha256(token.encode()).hexdigest()
        now = int(time.time())
        self._write("sessions", key, {
            "session_hash": key, "user_id": account["user_id"], "principal_id": account["principal_id"],
            "created_unix": now, "expires_unix": now + ttl,
        })
        return token

    def record_path(self, token: str) -> Path:
        return self.identity / "sessions" / f"{hashlib.sha256(token.encode()).hexdigest()}.json"

    def logout(self, token: str) -> None:
        self.record_path(token).unlink()

    def _write(self, folder: str, name: str, value: dict) -> None:
        (self.identity / folder / f"{name}.json").write_text(json.dumps(value))

    def close(self) -> None:
        if self._previous is None:
            os.environ.pop("ARXSHIP_VAULT_ROOT", None)
        else:
            os.environ["ARXSHIP_VAULT_ROOT"] = self._previous
        shutil.rmtree(self.root, ignore_errors=True)


def bearer(token: str) -> dict:
    return {"Authorization": f"Bearer {token}"}
