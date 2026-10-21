"""HTTP boundary for Remote ARXSHIP Drive.

The client supplies a session and a drive id. It does not supply an owner.
"""

import hashlib
from pathlib import Path

from fastapi import APIRouter, Depends, Request
from fastapi.responses import JSONResponse, Response
from pydantic import BaseModel
from sqlalchemy.orm import Session

from app.db.database import get_db
from app.services.remote_drive import (
    MAX_PAGE_LIMIT,
    REQUEST_LIMITER,
    RemoteDriveService,
    RemoteError,
    call,
    reject_untrusted_actor,
)

router = APIRouter(prefix="/remote", include_in_schema=False)


class CredentialBody(BaseModel):
    username: str = ""
    password: str = ""


class OperationBody(BaseModel):
    operation_id: str = ""


class PathBody(OperationBody):
    relative_path: str = ""
    expected_generation: str = ""


class FolderBody(PathBody):
    pass


class RenameBody(PathBody):
    new_name: str = ""
    expected_version_id: str = ""


class MoveBody(PathBody):
    destination_directory: str = ""
    expected_version_id: str = ""


class DeleteBody(PathBody):
    expected_version_id: str = ""


class RestoreBody(PathBody):
    version_id: str = ""


def blob_root(request: Request) -> Path:
    configured = getattr(request.app.state, "remote_blob_root", None)
    if configured:
        return Path(configured)
    return Path(__file__).resolve().parents[2] / "var" / "remote-blobs"


def service(request: Request, db: Session = Depends(get_db)) -> RemoteDriveService:
    return RemoteDriveService(
        db,
        blob_root(request),
        getattr(request.app.state, "storage_providers", None),
    )


def bearer(request: Request) -> str:
    header = request.headers.get("authorization", "")
    if not header.startswith("Bearer "):
        raise RemoteError(401, "unauthenticated", "Session is not valid")
    token = header.removeprefix("Bearer ").strip()
    reject_untrusted_actor(request.headers.get("x-arxship-actor"))
    key = hashlib.sha256(token.encode()).hexdigest()
    if not REQUEST_LIMITER.allow(key):
        raise RemoteError(429, "rate_limited", "Too many requests")
    return token


@router.post("/register")
def register(body: CredentialBody, remote: RemoteDriveService = Depends(service)):
    return call(lambda: remote.register(body.username, body.password))


@router.post("/login")
def login(body: CredentialBody, remote: RemoteDriveService = Depends(service)):
    return call(lambda: remote.login(body.username, body.password))


@router.post("/logout")
def logout(request: Request, remote: RemoteDriveService = Depends(service)):
    token = bearer(request)
    return call(lambda: remote.logout(token) or {"status": "signed-out"})


@router.post("/drives")
def create_drive(
    body: OperationBody,
    request: Request,
    remote: RemoteDriveService = Depends(service),
):
    token = bearer(request)
    return call(lambda: remote.create_drive(token, body.operation_id))


@router.get("/drives")
def list_drives(request: Request, remote: RemoteDriveService = Depends(service)):
    token = bearer(request)
    return call(lambda: remote.list_drives(token))


@router.get("/drives/{drive_id}/items")
def list_items(
    drive_id: str,
    request: Request,
    path: str = "",
    remote: RemoteDriveService = Depends(service),
):
    token = bearer(request)
    return call(lambda: remote.list_items(token, drive_id, path))


@router.get("/drives/{drive_id}/stat")
def stat_item(
    drive_id: str,
    request: Request,
    path: str = "",
    remote: RemoteDriveService = Depends(service),
):
    token = bearer(request)
    return call(lambda: remote.stat_item(token, drive_id, path))


@router.get("/drives/{drive_id}/content")
def read_file(
    drive_id: str,
    request: Request,
    path: str = "",
    remote: RemoteDriveService = Depends(service),
):
    token = bearer(request)

    def read():
        result = remote.read_file(token, drive_id, path)
        return Response(
            content=result["data"],
            media_type="application/octet-stream",
            headers={
                "X-Arxship-Generation": result["generation"],
                "X-Arxship-Version": result["version_id"] or "",
                "X-Arxship-Content-Hash": result["content_hash"] or "",
            },
        )

    return call(read)


@router.put("/drives/{drive_id}/content")
async def write_file(
    drive_id: str,
    request: Request,
    remote: RemoteDriveService = Depends(service),
):
    token = bearer(request)
    data = await request.body()
    path = request.headers.get("x-arxship-path", "")
    generation = request.headers.get("x-arxship-expected-generation", "")
    version = request.headers.get("x-arxship-expected-version", "")
    operation_id = request.headers.get("x-arxship-operation-id", "")
    return call(
        lambda: remote.write_file(
            token,
            drive_id,
            path,
            data,
            generation,
            version,
            operation_id,
        )
    )


@router.post("/drives/{drive_id}/folders")
def create_folder(
    drive_id: str,
    body: FolderBody,
    request: Request,
    remote: RemoteDriveService = Depends(service),
):
    token = bearer(request)
    return call(
        lambda: remote.create_folder(
            token,
            drive_id,
            body.relative_path,
            body.expected_generation,
            body.operation_id,
        )
    )


@router.post("/drives/{drive_id}/rename")
def rename_item(
    drive_id: str,
    body: RenameBody,
    request: Request,
    remote: RemoteDriveService = Depends(service),
):
    token = bearer(request)
    return call(
        lambda: remote.rename_item(
            token,
            drive_id,
            body.relative_path,
            body.new_name,
            body.expected_generation,
            body.expected_version_id,
            body.operation_id,
        )
    )


@router.post("/drives/{drive_id}/move")
def move_item(
    drive_id: str,
    body: MoveBody,
    request: Request,
    remote: RemoteDriveService = Depends(service),
):
    token = bearer(request)
    return call(
        lambda: remote.move_item(
            token,
            drive_id,
            body.relative_path,
            body.destination_directory,
            body.expected_generation,
            body.expected_version_id,
            body.operation_id,
        )
    )


@router.post("/drives/{drive_id}/delete")
def delete_item(
    drive_id: str,
    body: DeleteBody,
    request: Request,
    remote: RemoteDriveService = Depends(service),
):
    token = bearer(request)
    return call(
        lambda: remote.delete_item(
            token,
            drive_id,
            body.relative_path,
            body.expected_generation,
            body.expected_version_id,
            body.operation_id,
        )
    )


@router.get("/drives/{drive_id}/changes")
def list_changes(
    drive_id: str,
    request: Request,
    cursor: str = "",
    limit: int = 50,
    path: str = "",
    remote: RemoteDriveService = Depends(service),
):
    token = bearer(request)
    if limit < 1 or limit > MAX_PAGE_LIMIT:
        raise RemoteError(400, "validation", "Page size is invalid")
    return call(lambda: remote.list_changes(token, drive_id, cursor, limit, path or None))


@router.get("/drives/{drive_id}/versions")
def list_versions(
    drive_id: str,
    request: Request,
    path: str = "",
    remote: RemoteDriveService = Depends(service),
):
    token = bearer(request)
    return call(lambda: remote.list_versions(token, drive_id, path))


@router.get("/drives/{drive_id}/versions/{version_id}")
def read_version(
    drive_id: str,
    version_id: str,
    request: Request,
    remote: RemoteDriveService = Depends(service),
):
    token = bearer(request)

    def read():
        result = remote.read_version(token, drive_id, version_id)
        return Response(
            content=result["data"],
            media_type="application/octet-stream",
            headers={
                "X-Arxship-Generation": result["generation"],
                "X-Arxship-Version": result["version_id"],
                "X-Arxship-Content-Hash": result["content_hash"],
            },
        )

    return call(read)


@router.post("/drives/{drive_id}/restore")
def restore_version(
    drive_id: str,
    body: RestoreBody,
    request: Request,
    remote: RemoteDriveService = Depends(service),
):
    token = bearer(request)
    return call(
        lambda: remote.restore_version(
            token,
            drive_id,
            body.relative_path,
            body.version_id,
            body.expected_generation,
            body.operation_id,
        )
    )


def remote_error_response(error: RemoteError) -> JSONResponse:
    body = {"code": error.code, "message": error.message}
    if error.conflict:
        body["conflict"] = error.conflict
    return JSONResponse(status_code=error.status, content={"error": body})
