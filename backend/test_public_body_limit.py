"""BUG-9: the public API body limits hold without Content-Length.

A chunked body (Transfer-Encoding: chunked, no Content-Length) over the JSON
or file limit is the same HTTP 400 "Request is too large" as a declared one,
before authentication or parsing. Small chunked bodies still reach the route.
No rows or files are created.
"""

import test_guard as _guard  # first: refuses any database but the test one

from fastapi.testclient import TestClient

from app import main

client = TestClient(main.app)
JSON = {"Content-Type": "application/json"}


def chunked(total: int, first: bytes = b"", last: bytes = b"", piece: int = 1024 * 1024):
    def body():
        yield first
        sent = 0
        while sent < total:
            n = min(piece, total - sent)
            yield b" " * n
            sent += n
        yield last
    return body()


def assert_too_large(response):
    assert response.status_code == 400, (response.status_code, response.text)
    error = response.json()["error"]
    assert error["code"] == "invalid_request" and error["message"] == "Request is too large", error
    assert response.headers["X-Request-Id"] == error["request_id"], response.headers


def test_chunked_json_over_limit_is_refused():
    response = client.post("/api/v1/auth/register", headers=JSON,
                           content=chunked(main.MAX_PUBLIC_JSON_BYTES + 1024, b"{", b"}"))
    assert_too_large(response)


def test_chunked_file_over_limit_is_refused_before_auth():
    response = client.put("/api/v1/drives/drv_missing/content", headers={"X-Arxship-Path": "big.bin"},
                          content=chunked(main.MAX_PUBLIC_FILE_BYTES + 1024))
    assert_too_large(response)


def test_declared_length_over_limit_is_still_refused():
    response = client.post("/api/v1/auth/register", headers=JSON, content=b"{" + b" " * main.MAX_PUBLIC_JSON_BYTES + b"}")
    assert_too_large(response)


def test_small_chunked_bodies_reach_the_route():
    response = client.post("/api/v1/auth/register", headers=JSON, content=chunked(10, b"{", b"}"))
    assert response.status_code == 400 and response.json()["error"]["message"] != "Request is too large", response.text
    response = client.put("/api/v1/drives/drv_missing/content", headers={"X-Arxship-Path": "a.txt"},
                          content=chunked(3))
    assert response.status_code == 401, (response.status_code, response.text)


def test_remote_chunked_bodies_over_limit_are_refused_before_auth():
    response = client.post("/remote/register", headers=JSON,
                           content=chunked(main.MAX_PUBLIC_JSON_BYTES + 1024, b"{", b"}"))
    assert response.status_code == 400, (response.status_code, response.text)
    assert response.json()["error"] == {"code": "validation", "message": "Request is too large"}, response.text
    response = client.put("/remote/drives/drv_missing/content", headers={"X-Arxship-Path": "big.bin"},
                          content=chunked(main.MAX_PUBLIC_FILE_BYTES + 1024))
    assert response.status_code == 400, (response.status_code, response.text)
    assert response.json()["error"] == {"code": "validation", "message": "File is too large"}, response.text


def test_document_upload_chunked_over_limit_is_refused_before_auth():
    response = client.post("/documents/upload", headers={"Content-Type": "multipart/form-data; boundary=x"},
                           content=chunked(12 * 1024 * 1024))
    assert response.status_code == 413, (response.status_code, response.text)
    assert response.json() == {"detail": "The file is too large."}, response.text


def test_chat_chunked_over_limit_is_still_413():
    response = client.post("/chat", headers=JSON, content=chunked(main.MAX_CHAT_BODY_BYTES + 1024, b"{", b"}"))
    assert response.status_code == 413, (response.status_code, response.text)
    assert response.json() == {"detail": main.CHAT_TOO_LARGE}, response.text


def test_other_paths_have_a_default_limit():
    response = client.post("/anything-else", headers=JSON,
                           content=chunked(main.MAX_PUBLIC_JSON_BYTES + 1024, b"{", b"}"))
    assert response.status_code == 413, (response.status_code, response.text)


TESTS = [value for name, value in globals().items() if name.startswith("test_")]
for test in TESTS:
    test()
    print(f"ok {test.__name__}")
print(f"{len(TESTS)} passed")
