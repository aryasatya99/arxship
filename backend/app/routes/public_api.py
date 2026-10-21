"""ARXSHIP public API v1.

Identity comes from the bearer session. A drive id selects a resource.
It does not choose an owner. Paths are logical Drive paths, not host paths.

Mutations require the current drive generation and an Idempotency-Key.
The key is an operation id, `op_` plus 32 lowercase hex characters, scoped
to the authenticated user. The same user, key, and body return the first
result. The same key with a different body is a conflict. Another user's
key is a conflict and does not return that user's result.

A stale generation or file version is HTTP 409 and writes nothing.
The conflict object names the current and requested revisions. It does not choose a winner.
GET /drives/{drive_id}/changes lists applied mutations. It does not return file bytes.
Historical versions cannot be deleted through this API.
An X-Arxship-Actor value of agent is rejected. The session user is the actor.
"""

import hashlib

from fastapi import APIRouter, Depends, Header, Query, Request
from fastapi.responses import JSONResponse, Response
from fastapi.security import HTTPAuthorizationCredentials, HTTPBearer
from pydantic import BaseModel, ConfigDict, Field

from app.routes.remote_drive import service as remote_service
from app.services.remote_drive import (
    AUTH_FAILED,
    DEFAULT_PAGE_LIMIT,
    MAX_PAGE_LIMIT,
    REQUEST_LIMITER,
    RemoteDriveService,
    RemoteError,
    call,
    current_request_id,
    paginate,
    parse_byte_range,
    reject_untrusted_actor,
)

class ErrorBody(BaseModel):
    code: str = Field(description="Stable code such as conflict, forbidden, or invalid_path.")
    message: str
    request_id: str = Field(description="Opaque request id. It is not a credential.")


class ErrorResponse(BaseModel):
    error: ErrorBody


router = APIRouter(
    prefix="/api/v1",
    tags=["ARXSHIP API v1"],
    responses={
        400: {"model": ErrorResponse, "description": "invalid_request or invalid_path."},
        401: {"model": ErrorResponse, "description": "authentication_required or authentication_failed."},
        403: {"model": ErrorResponse, "description": "forbidden. The Drive is not available."},
        404: {"model": ErrorResponse, "description": "not_found."},
        409: {
            "model": ErrorResponse,
            "description": "conflict or already_exists. The Drive is unchanged.",
        },
        429: {
            "model": ErrorResponse,
            "description": "rate_limited. The prototype cap is 120 requests per minute per session in this process.",
        },
    },
)
_bearer = HTTPBearer(auto_error=False, description="Session token from POST /api/v1/auth/login.")


def publish(value):
    """Drop blob filenames. The content digest is the blob file name on the server."""
    if isinstance(value, dict):
        value.pop("content_hash", None)
        for child in value.values():
            publish(child)
    elif isinstance(value, list):
        for child in value:
            publish(child)
    return value


def finish(action):
    return publish(call(action))


def public_error_response(error: RemoteError) -> JSONResponse:
    code = error.code
    message = error.message
    if code == "unauthenticated":
        code = "authentication_failed" if message == AUTH_FAILED else "authentication_required"
    elif code == "unauthorized":
        code = "forbidden"
    elif code == "validation" and message == "Path is invalid":
        code = "invalid_path"
    elif code == "validation":
        code = "invalid_request"
    elif code == "conflict" and message == "An item with this name already exists":
        code = "already_exists"
    elif code == "not_found":
        code = "not_found"
    elif code == "rate_limited":
        code = "rate_limited"
    elif code == "unsupported":
        code = "unsupported"
    elif code == "conflict":
        code = "conflict"
    else:
        code = "server_error"
        message = "The request could not be completed."
    body = {
        "code": code,
        "message": message,
        "request_id": current_request_id(),
    }
    if error.conflict:
        body["conflict"] = error.conflict
    return JSONResponse(status_code=error.status, content={"error": body})


class CredentialBody(BaseModel):
    model_config = ConfigDict(extra="forbid")
    username: str = Field(description="Account name. It is not the authority id.")
    password: str = Field(description="Sent only to register or log in.")


class DriveCreateBody(BaseModel):
    model_config = ConfigDict(extra="forbid")
    name: str = Field(default="ARXSHIP Drive", max_length=64)


class FolderBody(BaseModel):
    model_config = ConfigDict(extra="forbid")
    relative_path: str = Field(description="Logical path inside the Drive.")
    expected_generation: str = Field(description="Drive generation from the last read.")


class RenameBody(FolderBody):
    new_name: str
    expected_version_id: str = ""


class MoveBody(FolderBody):
    destination_directory: str
    expected_version_id: str = ""


class DeleteBody(FolderBody):
    expected_version_id: str = ""


class RestoreBody(FolderBody):
    version_id: str


def session_token(
    request: Request,
    credentials: HTTPAuthorizationCredentials | None = Depends(_bearer),
    actor: str | None = Header(default=None, alias="X-Arxship-Actor"),
) -> str:
    """Require a bearer session. A user id in the body is not accepted."""
    reject_untrusted_actor(actor)
    if credentials is None or credentials.scheme.lower() != "bearer":
        raise RemoteError(401, "unauthenticated", "Session is not valid")
    token = credentials.credentials.strip()
    key = hashlib.sha256(token.encode()).hexdigest()
    if not REQUEST_LIMITER.allow(key):
        raise RemoteError(429, "rate_limited", "Too many requests")
    return token


def idempotency_key(key: str = Header(alias="Idempotency-Key")) -> str:
    """Operation id scoped to the authenticated user. Same key and body replay. A different body conflicts."""
    return key.strip()


def page_limit(limit: int) -> int:
    if limit < 1 or limit > MAX_PAGE_LIMIT:
        raise RemoteError(400, "validation", "Page size is invalid")
    return limit


@router.post("/auth/register", summary="Create a local API account")
def register(body: CredentialBody, remote: RemoteDriveService = Depends(remote_service)):
    """Creates an account. The response user id is opaque. Duplicate names are not distinguished from invalid names."""
    return finish(lambda: remote.register(body.username, body.password))


@router.post("/auth/login", summary="Create a bearer session")
def login(body: CredentialBody, remote: RemoteDriveService = Depends(remote_service)):
    """Returns a session token. Wrong passwords and unknown accounts share one failure message. The token is not a user id."""
    return finish(lambda: remote.login(body.username, body.password))


@router.post("/auth/logout", summary="Revoke the current session")
def logout(
    request: Request,
    token: str = Depends(session_token),
    remote: RemoteDriveService = Depends(remote_service),
):
    return finish(lambda: remote.logout(token) or {"status": "signed-out"})


@router.get("/drives", summary="List Drives the caller owns")
def list_drives(
    token: str = Depends(session_token),
    cursor: str = "",
    limit: int = Query(default=DEFAULT_PAGE_LIMIT),
    remote: RemoteDriveService = Depends(remote_service),
):
    """Pages are bounded. `next_cursor` is opaque. A foreign Drive is not listed."""

    def run():
        drives = remote.list_drives(token)["drives"]
        page, next_cursor = paginate(drives, cursor, page_limit(limit), lambda item: item["drive_id"])
        return {"drives": page, "next_cursor": next_cursor}

    return finish(run)


@router.post("/drives", summary="Create a Drive owned by the session")
def create_drive(
    body: DriveCreateBody,
    token: str = Depends(session_token),
    operation_id: str = Depends(idempotency_key),
    remote: RemoteDriveService = Depends(remote_service),
):
    """The owner is the session user. Idempotency-Key is required. There is no owner field."""
    return finish(lambda: remote.create_drive(token, operation_id, body.name))


@router.get("/drives/{drive_id}", summary="Read one Drive")
def get_drive(
    drive_id: str,
    token: str = Depends(session_token),
    remote: RemoteDriveService = Depends(remote_service),
):
    """A Drive the caller does not own returns the same unavailable response as a missing Drive."""

    def run():
        remote.list_items(token, drive_id, "")
        found = [item for item in remote.list_drives(token)["drives"] if item["drive_id"] == drive_id]
        if not found:
            raise RemoteError(403, "unauthorized", "Drive is not available")
        return found[0]

    return finish(run)


@router.get("/drives/{drive_id}/items", summary="List one logical directory")
def list_items(
    drive_id: str,
    path: str = Query(default="", description="Logical directory. Empty is the Drive root."),
    cursor: str = "",
    limit: int = Query(default=DEFAULT_PAGE_LIMIT),
    token: str = Depends(session_token),
    remote: RemoteDriveService = Depends(remote_service),
):
    """`path` is not a host path. Traversal and encoded traversal are rejected before listing."""

    def run():
        listed = remote.list_items(token, drive_id, path)
        page, next_cursor = paginate(
            listed["items"],
            cursor,
            page_limit(limit),
            lambda item: item["relative_path"],
        )
        listed["items"] = page
        listed["next_cursor"] = next_cursor
        return listed

    return finish(run)


@router.get("/drives/{drive_id}/stat", summary="Stat one logical item")
def stat_item(
    drive_id: str,
    path: str = "",
    token: str = Depends(session_token),
    remote: RemoteDriveService = Depends(remote_service),
):
    return finish(lambda: remote.stat_item(token, drive_id, path))


@router.get("/drives/{drive_id}/content", summary="Read file bytes")
def read_content(
    drive_id: str,
    path: str = "",
    byte_range: str | None = Header(default=None, alias="Range"),
    token: str = Depends(session_token),
    remote: RemoteDriveService = Depends(remote_service),
):
    """A request without Range returns the whole file, at most 32 MiB, with status 200.
    `Range: bytes=start-end` returns 206. An unsatisfiable range returns 416.
    One range is at most 1 MiB. Historical version reads stay on the version route."""

    def read():
        generation_headers = {}
        if byte_range:
            start, end = parse_byte_range(byte_range)
            result = remote.read_file_range(token, drive_id, path, start, end)
            generation_headers = {
                "Accept-Ranges": "bytes",
                "Content-Range": f"bytes {result['start']}-{result['end']}/{result['size_bytes']}",
                "Content-Length": str(len(result["data"])),
                "X-Arxship-Generation": result["generation"],
                "X-Arxship-Version": result["version_id"] or "",
            }
            return Response(
                content=result["data"],
                status_code=206,
                media_type="application/octet-stream",
                headers=generation_headers,
            )
        result = remote.read_file(token, drive_id, path)
        return Response(
            content=result["data"],
            media_type="application/octet-stream",
            headers={
                "Accept-Ranges": "bytes",
                "Content-Length": str(len(result["data"])),
                "X-Arxship-Generation": result["generation"],
                "X-Arxship-Version": result["version_id"] or "",
            },
        )

    return finish(read)


@router.put("/drives/{drive_id}/content", summary="Write file bytes")
async def write_content(
    drive_id: str,
    request: Request,
    token: str = Depends(session_token),
    operation_id: str = Depends(idempotency_key),
    path: str = Header(alias="X-Arxship-Path"),
    generation: str = Header(alias="X-Arxship-Expected-Generation"),
    version: str = Header(default="", alias="X-Arxship-Expected-Version"),
    remote: RemoteDriveService = Depends(remote_service),
):
    """Send the current generation and file version. A mismatch returns 409 and does not write. Idempotency-Key scopes the retry to this user."""
    data = await request.body()
    return finish(
        lambda: remote.write_file(token, drive_id, path, data, generation, version, operation_id)
    )


@router.post("/drives/{drive_id}/folders", summary="Create a folder")
def create_folder(
    drive_id: str,
    body: FolderBody,
    token: str = Depends(session_token),
    operation_id: str = Depends(idempotency_key),
    remote: RemoteDriveService = Depends(remote_service),
):
    return finish(
        lambda: remote.create_folder(
            token, drive_id, body.relative_path, body.expected_generation, operation_id
        )
    )


@router.post("/drives/{drive_id}/rename", summary="Rename inside the same parent")
def rename_item(
    drive_id: str,
    body: RenameBody,
    token: str = Depends(session_token),
    operation_id: str = Depends(idempotency_key),
    remote: RemoteDriveService = Depends(remote_service),
):
    """Rename keeps the file id and version history."""
    return finish(
        lambda: remote.rename_item(
            token,
            drive_id,
            body.relative_path,
            body.new_name,
            body.expected_generation,
            body.expected_version_id,
            operation_id,
        )
    )


@router.post("/drives/{drive_id}/move", summary="Move inside this Drive")
def move_item(
    drive_id: str,
    body: MoveBody,
    token: str = Depends(session_token),
    operation_id: str = Depends(idempotency_key),
    remote: RemoteDriveService = Depends(remote_service),
):
    return finish(
        lambda: remote.move_item(
            token,
            drive_id,
            body.relative_path,
            body.destination_directory,
            body.expected_generation,
            body.expected_version_id,
            operation_id,
        )
    )


@router.post("/drives/{drive_id}/delete", summary="Delete a live item")
def delete_item(
    drive_id: str,
    body: DeleteBody,
    token: str = Depends(session_token),
    operation_id: str = Depends(idempotency_key),
    remote: RemoteDriveService = Depends(remote_service),
):
    """Deletes the live item. Historical versions stay readable and cannot be deleted here."""
    return finish(
        lambda: remote.delete_item(
            token,
            drive_id,
            body.relative_path,
            body.expected_generation,
            body.expected_version_id,
            operation_id,
        )
    )


@router.get("/drives/{drive_id}/versions", summary="List versions of one logical path")
def list_versions(
    drive_id: str,
    path: str = "",
    cursor: str = "",
    limit: int = Query(default=DEFAULT_PAGE_LIMIT),
    token: str = Depends(session_token),
    remote: RemoteDriveService = Depends(remote_service),
):
    def run():
        listed = remote.list_versions(token, drive_id, path)
        page, next_cursor = paginate(
            listed["versions"],
            cursor,
            page_limit(limit),
            lambda item: item["version_id"],
        )
        listed["versions"] = page
        listed["next_cursor"] = next_cursor
        return listed

    return finish(run)


@router.get("/drives/{drive_id}/versions/{version_id}", summary="Read one historical version")
def read_version(
    drive_id: str,
    version_id: str,
    token: str = Depends(session_token),
    remote: RemoteDriveService = Depends(remote_service),
):
    def read():
        result = remote.read_version(token, drive_id, version_id)
        return Response(
            content=result["data"],
            media_type="application/octet-stream",
            headers={
                "X-Arxship-Generation": result["generation"],
                "X-Arxship-Version": result["version_id"],
            },
        )

    return finish(read)


@router.get("/drives/{drive_id}/changes", summary="List applied Drive mutations")
def list_changes(
    drive_id: str,
    cursor: str = "",
    limit: int = DEFAULT_PAGE_LIMIT,
    path: str | None = None,
    token: str = Depends(session_token),
    remote: RemoteDriveService = Depends(remote_service),
):
    """One page of logical mutations. File bytes stay on the content route."""
    bounded = page_limit(limit)
    return finish(lambda: remote.list_changes(token, drive_id, cursor, bounded, path))


@router.post("/drives/{drive_id}/restore", summary="Restore a version as a new version")
def restore_version(
    drive_id: str,
    body: RestoreBody,
    token: str = Depends(session_token),
    operation_id: str = Depends(idempotency_key),
    remote: RemoteDriveService = Depends(remote_service),
):
    """Restore appends a version. It does not remove the older one."""
    return finish(
        lambda: remote.restore_version(
            token,
            drive_id,
            body.relative_path,
            body.version_id,
            body.expected_generation,
            operation_id,
        )
    )
