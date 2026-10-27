"""F4-M1: the Claude provider, with a fake Anthropic SDK only.

No real API call is made and nothing is billed. The key comes from one
request header the desktop app adds (from the macOS keychain); it is never
read from the environment or .env, never stored, and never echoed.
"""

import test_guard as _guard  # first: refuses any database but the test one

import asyncio
import json
import os
import sys
import types

from fastapi.testclient import TestClient

from app.services.ai_providers import ProviderError, ProviderUnavailable, get_provider
from app.services.ai_providers.keys import anthropic_key
from session_fixture import ScratchVault, bearer

KEY = "sk-ant-api03-TESTONLY-fakefakefake-0000"
passed = 0


def check(name, run):
    global passed
    run()
    passed += 1
    print(f"ok - {name}")


class FakeMessages:
    def __init__(self, owner):
        self.owner = owner

    async def create(self, **request):
        self.owner.requests.append(request)
        if self.owner.fail:
            raise RuntimeError(f"401 invalid x-api-key {self.owner.api_key}")
        content = [types.SimpleNamespace(type="text", text=self.owner.reply)]
        return types.SimpleNamespace(content=content, stop_reason=self.owner.stop_reason, model=request["model"],
                                     usage=types.SimpleNamespace(input_tokens=120, output_tokens=40))


class FakeSDK:
    """Stands in for `import anthropic`; records what would have been sent."""

    def __init__(self):
        self.requests = []
        self.keys = []
        self.reply = '{"ok": true}'
        self.stop_reason = "end_turn"
        self.fail = False
        self.api_key = ""
        sdk = self

        class AsyncAnthropic:
            def __init__(self, api_key=None, **_options):
                sdk.keys.append(api_key)
                sdk.api_key = api_key
                self.beta = types.SimpleNamespace(messages=FakeMessages(sdk))

        self.module = types.ModuleType("anthropic")
        self.module.AsyncAnthropic = AsyncAnthropic


def with_key(key, body):
    token = anthropic_key.set(key)
    try:
        return body()
    finally:
        anthropic_key.reset(token)


def claude():
    return get_provider("claude")


def the_environment_never_configures_claude():
    os.environ["ANTHROPIC_API_KEY"] = KEY
    try:
        status = asyncio.run(claude().availability())
    finally:
        os.environ.pop("ANTHROPIC_API_KEY")
    assert (status.available, status.label) == (False, "Not configured")
    assert claude().model() == "claude-sonnet-5-5", "Sonnet by default"


def a_key_without_the_sdk_is_not_installed():
    sys.modules.pop("anthropic", None)
    original = sys.meta_path[:]
    try:
        class Block:
            def find_spec(self, name, *_):
                if name == "anthropic":
                    raise ImportError("blocked for the test")
                return None

        sys.meta_path.insert(0, Block())
        status = with_key(KEY, lambda: asyncio.run(claude().availability()))
    finally:
        sys.meta_path[:] = original
    assert (status.available, status.label) == (False, "Not installed")


def a_structured_request_has_the_schema_model_and_fallbacks():
    sdk = FakeSDK()
    sys.modules["anthropic"] = sdk.module
    try:
        schema = {"type": "object", "properties": {"title": {"type": "string"}}, "required": ["title"]}
        reply = with_key(KEY, lambda: asyncio.run(claude().generate_structured("system", "prompt", max_tokens=900, schema=schema)))
    finally:
        sys.modules.pop("anthropic", None)
    assert json.loads(reply) == {"ok": True}
    assert sdk.keys == [KEY]
    request = sdk.requests[0]
    assert request["model"] == "claude-sonnet-5-5"
    assert request["max_tokens"] >= 900
    assert request["output_config"]["format"] == {"type": "json_schema", "schema": schema}
    assert request["betas"] == ["server-side-fallback-2026-07-01"] and request["fallbacks"] == "default"
    assert request["system"] == "system" and request["messages"] == [{"role": "user", "content": "prompt"}]


def failures_and_refusals_never_echo_the_key():
    sdk = FakeSDK()
    sdk.fail = True
    sys.modules["anthropic"] = sdk.module
    try:
        try:
            with_key(KEY, lambda: asyncio.run(claude().generate("s", "p")))
        except ProviderError as error:
            assert KEY not in str(error) and "sk-ant" not in str(error), str(error)
        else:
            raise AssertionError("a failure was hidden")
        sdk.fail = False
        sdk.stop_reason = "refusal"
        try:
            with_key(KEY, lambda: asyncio.run(claude().generate("s", "p")))
        except ProviderError as error:
            assert str(error) == "Claude declined this request."
        else:
            raise AssertionError("a refusal was hidden")
    finally:
        sys.modules.pop("anthropic", None)
    try:
        asyncio.run(claude().generate("s", "p"))
    except ProviderUnavailable as error:
        assert str(error) == "Claude is not configured."


def the_key_header_reaches_only_that_request():
    from app import main

    sdk = FakeSDK()
    sys.modules["anthropic"] = sdk.module
    vault = ScratchVault()
    try:
        client = TestClient(main.app)
        statuses = {entry["id"]: entry for entry in client.get("/ai/providers").json()["providers"]}
        assert statuses["claude"]["status"] == "Not configured", "no header, not configured"
        keyed = {entry["id"]: entry for entry in client.get("/ai/providers", headers={"X-Arxship-Anthropic-Key": KEY}).json()["providers"]}
        assert keyed["claude"]["available"] is True
        assert KEY not in json.dumps(keyed)
        assert anthropic_key.get() is None, "nothing is left behind after the request"
        session = bearer(vault.session(vault.account("claude")))
        sdk.reply = json.dumps({"title": "Memo", "sections": [{"heading": "Isi", "paragraphs": ["Halo."]}]})
        reply = client.post("/office/draft", json={"kind": "document", "prompt": "memo", "provider": "claude"},
                            headers={**session, "X-Arxship-Anthropic-Key": KEY})
        assert reply.status_code == 200, reply.text
        assert reply.json()["model"] == "claude-sonnet-5-5"
        assert KEY not in reply.text
    finally:
        sys.modules.pop("anthropic", None)
        vault.close()


check("the environment never configures Claude", the_environment_never_configures_claude)
check("a key without the SDK is 'Not installed'", a_key_without_the_sdk_is_not_installed)
check("a structured request carries the schema, model and fallbacks", a_structured_request_has_the_schema_model_and_fallbacks)
check("failures and refusals never echo the key", failures_and_refusals_never_echo_the_key)
check("the key header reaches only that request", the_key_header_reaches_only_that_request)
print(f"\n{passed} Claude provider tests passed (fake SDK, no API calls)")
