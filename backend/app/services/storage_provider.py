"""Server-side object storage for Remote Drive bytes.

Metadata stays in PostgreSQL. This module stores file bytes.
A client never chooses the bucket, endpoint, credential, or object key.
The object key is a server prefix plus the content digest.
"""

from __future__ import annotations

import hashlib
import os
import re
from pathlib import Path

_DIGEST = re.compile(r"[0-9a-f]{64}")
LOCAL_PROVIDER_ID = "prv_local"
S3_PROVIDER_ID = "prv_s3"


class ProviderFailure(Exception):
    """Storage failure that is safe to map onto a public error.

    `kind` is not_found, unavailable, timeout, or configuration.
    The message is the kind. It does not carry credentials or endpoints.
    """

    def __init__(self, kind: str):
        super().__init__(kind)
        self.kind = kind


class TransportError(Exception):
    def __init__(self, kind: str):
        super().__init__(kind)
        self.kind = kind


class LocalBlobProvider:
    """Content-addressed files under a server directory."""

    def __init__(self, root: Path):
        self.root = Path(root)

    def put(self, digest: str, data: bytes) -> None:
        target = self._target(digest)
        self.root.mkdir(parents=True, exist_ok=True)
        if target.exists():
            return
        temporary = self.root / f".{digest}.tmp"
        temporary.write_bytes(data)
        os.replace(temporary, target)

    def get(self, digest: str) -> bytes:
        target = self._target(digest)
        if not target.is_file():
            raise ProviderFailure("not_found")
        data = target.read_bytes()
        if hashlib.sha256(data).hexdigest() != digest:
            raise ProviderFailure("unavailable")
        return data

    def get_range(self, digest: str, start: int, end: int) -> bytes:
        """Read one inclusive span. This does not load the rest of the object."""
        target = self._target(digest)
        if not target.is_file():
            raise ProviderFailure("not_found")
        size = target.stat().st_size
        if start < 0 or end < start or end >= size:
            raise ProviderFailure("configuration")
        length = end - start + 1
        with target.open("rb") as handle:
            handle.seek(start)
            data = handle.read(length)
        if len(data) != length:
            raise ProviderFailure("unavailable")
        return data

    def delete(self, digest: str) -> None:
        target = self._target(digest)
        if target.is_file():
            target.unlink()

    def exists(self, digest: str) -> bool:
        try:
            return self._target(digest).is_file()
        except ProviderFailure:
            return False

    def head(self, digest: str) -> dict | None:
        target = self._target(digest)
        if not target.is_file():
            return None
        return {"size_bytes": target.stat().st_size}

    def save(self, content_hash: str, data: bytes) -> None:
        self.put(content_hash, data)

    def read(self, content_hash: str) -> bytes:
        return self.get(content_hash)

    def _target(self, digest: str) -> Path:
        if not _DIGEST.fullmatch(digest or ""):
            raise ProviderFailure("configuration")
        target = (self.root / digest).resolve()
        if target.parent != self.root.resolve():
            raise ProviderFailure("configuration")
        return target


class BlobStore(LocalBlobProvider):
    """Name kept for the Step 16 local blob directory."""


class UnavailableTransport:
    """Configured endpoint with no live client. Calls fail closed."""

    def put_object(self, bucket: str, key: str, data: bytes) -> None:
        raise TransportError("unavailable")

    def get_object(self, bucket: str, key: str) -> bytes:
        raise TransportError("unavailable")

    def delete_object(self, bucket: str, key: str) -> None:
        raise TransportError("unavailable")

    def head_object(self, bucket: str, key: str) -> dict | None:
        raise TransportError("unavailable")

    def get_object_range(self, bucket: str, key: str, start: int, end: int) -> bytes:
        raise TransportError("unavailable")


class MemoryObjectTransport:
    """Deterministic stand-in for an S3-compatible endpoint."""

    def __init__(self):
        self.objects: dict[tuple[str, str], bytes] = {}
        self.failure: str | None = None
        self.full_reads = 0
        self.range_reads: list[tuple[int, int]] = []

    def put_object(self, bucket: str, key: str, data: bytes) -> None:
        self._check(bucket, key)
        self.objects[(bucket, key)] = bytes(data)

    def get_object(self, bucket: str, key: str) -> bytes:
        self._check(bucket, key)
        self.full_reads += 1
        found = self.objects.get((bucket, key))
        if found is None:
            raise TransportError("not_found")
        return found

    def get_object_range(self, bucket: str, key: str, start: int, end: int) -> bytes:
        self._check(bucket, key)
        found = self.objects.get((bucket, key))
        if found is None:
            raise TransportError("not_found")
        if start < 0 or end < start or end >= len(found):
            raise TransportError("configuration")
        self.range_reads.append((start, end))
        return found[start : end + 1]

    def delete_object(self, bucket: str, key: str) -> None:
        self._check(bucket, key)
        self.objects.pop((bucket, key), None)

    def head_object(self, bucket: str, key: str) -> dict | None:
        self._check(bucket, key)
        found = self.objects.get((bucket, key))
        if found is None:
            return None
        return {"size_bytes": len(found)}

    def _check(self, bucket: str, key: str) -> None:
        if self.failure:
            raise TransportError(self.failure)
        if not bucket or not key or ".." in key or key.startswith("/"):
            raise TransportError("configuration")


class S3CompatibleProvider:
    """S3-compatible object store addressed only by a content digest.

    Credentials stay on this object. They are not part of Drive metadata
    and are not included in the provider's text form.
    """

    def __init__(
        self,
        transport,
        bucket: str,
        prefix: str = "",
        endpoint: str = "",
        region: str = "",
        access_key: str = "",
        secret_key: str = "",
    ):
        if not bucket or "/" in bucket or "\\" in bucket:
            raise ProviderFailure("configuration")
        self._transport = transport
        self._bucket = bucket
        self._prefix = _clean_prefix(prefix)
        self._endpoint = endpoint
        self._region = region
        self._access_key = access_key
        self._secret_key = secret_key

    def __repr__(self) -> str:
        return "S3CompatibleProvider(configured)"

    def redacted(self) -> dict:
        return {"kind": "s3", "configured": True}

    def put(self, digest: str, data: bytes) -> None:
        self._call(lambda: self._transport.put_object(self._bucket, self._key(digest), data))

    def get(self, digest: str) -> bytes:
        return self._call(lambda: self._transport.get_object(self._bucket, self._key(digest)))

    def get_range(self, digest: str, start: int, end: int) -> bytes:
        key = self._key(digest)
        reader = getattr(self._transport, "get_object_range", None)
        if reader is None:
            raise ProviderFailure("unavailable")
        return self._call(lambda: reader(self._bucket, key, start, end))

    def delete(self, digest: str) -> None:
        self._call(lambda: self._transport.delete_object(self._bucket, self._key(digest)))

    def exists(self, digest: str) -> bool:
        try:
            return self.head(digest) is not None
        except ProviderFailure:
            return False

    def head(self, digest: str) -> dict | None:
        return self._call(lambda: self._transport.head_object(self._bucket, self._key(digest)))

    def _key(self, digest: str) -> str:
        if not _DIGEST.fullmatch(digest or ""):
            raise ProviderFailure("configuration")
        return f"{self._prefix}{digest}"

    def _call(self, action):
        try:
            return action()
        except ProviderFailure:
            raise
        except TransportError as error:
            kind = error.kind if error.kind in {"not_found", "timeout", "configuration"} else "unavailable"
            raise ProviderFailure(kind) from None
        except Exception:
            raise ProviderFailure("unavailable") from None


class ProviderRegistry:
    def __init__(self):
        self._providers: dict[str, object] = {}
        self.default_id = LOCAL_PROVIDER_ID

    @classmethod
    def local_only(cls, root: Path) -> "ProviderRegistry":
        registry = cls()
        registry.install(LOCAL_PROVIDER_ID, LocalBlobProvider(root))
        return registry

    def install(self, provider_id: str, provider) -> None:
        if not re.fullmatch(r"prv_[a-z0-9_]{1,24}", provider_id):
            raise ProviderFailure("configuration")
        self._providers[provider_id] = provider

    def get(self, provider_id: str):
        return self._providers.get(provider_id)

    def with_local(self, root: Path) -> "ProviderRegistry":
        """Bind local bytes to this request's directory. Other providers stay."""
        clone = ProviderRegistry()
        clone.default_id = self.default_id
        for provider_id, provider in self._providers.items():
            if provider_id == LOCAL_PROVIDER_ID:
                continue
            clone._providers[provider_id] = provider
        clone.install(LOCAL_PROVIDER_ID, LocalBlobProvider(root))
        if clone.get(clone.default_id) is None:
            clone.default_id = LOCAL_PROVIDER_ID
        return clone


def _clean_prefix(prefix: str) -> str:
    if prefix == "":
        return ""
    if (
        ".." in prefix
        or prefix.startswith("/")
        or "\\" in prefix
        or "\0" in prefix
        or not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._/-]{0,200}", prefix)
    ):
        raise ProviderFailure("configuration")
    if not prefix.endswith("/"):
        prefix += "/"
    return prefix


def provider_from_mapping(config: dict) -> S3CompatibleProvider | None:
    """Build an S3 provider from server configuration. Incomplete config is absent."""
    endpoint = str(config.get("endpoint") or "")
    bucket = str(config.get("bucket") or "")
    access_key = str(config.get("access_key") or "")
    secret_key = str(config.get("secret_key") or "")
    if not endpoint or not bucket or not access_key or not secret_key:
        return None
    transport = config.get("transport")
    if transport is None:
        transport = UnavailableTransport()
    return S3CompatibleProvider(
        transport=transport,
        bucket=bucket,
        prefix=str(config.get("prefix") or ""),
        endpoint=endpoint,
        region=str(config.get("region") or ""),
        access_key=access_key,
        secret_key=secret_key,
    )


def provider_from_environ(env: dict | None = None) -> S3CompatibleProvider | None:
    source = os.environ if env is None else env
    return provider_from_mapping(
        {
            "endpoint": source.get("ARXSHIP_S3_ENDPOINT", ""),
            "bucket": source.get("ARXSHIP_S3_BUCKET", ""),
            "region": source.get("ARXSHIP_S3_REGION", ""),
            "access_key": source.get("ARXSHIP_S3_ACCESS_KEY", ""),
            "secret_key": source.get("ARXSHIP_S3_SECRET_KEY", ""),
            "prefix": source.get("ARXSHIP_S3_PREFIX", ""),
            "transport": source.get("_transport"),
        }
    )


def registry_for(root: Path, env: dict | None = None) -> ProviderRegistry:
    registry = ProviderRegistry.local_only(root)
    try:
        s3 = provider_from_environ(env)
    except ProviderFailure:
        s3 = None
    if s3 is None:
        return registry
    registry.install(S3_PROVIDER_ID, s3)
    source = os.environ if env is None else env
    if source.get("ARXSHIP_STORAGE_DEFAULT") == S3_PROVIDER_ID and source.get("_transport") is not None:
        registry.default_id = S3_PROVIDER_ID
    return registry
