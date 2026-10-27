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

    async def count_tokens(self, **request):
        self.owner.counted.append(request)
        return types.SimpleNamespace(input_tokens=self.owner.input_tokens)

    async def create(self, **request):
        self.owner.requests.append(request)
        if self.owner.fail:
            raise RuntimeError(f"401 invalid x-api-key {self.owner.api_key}")
        content = [types.SimpleNamespace(type="text", text=self.owner.reply)]
        return types.SimpleNamespace(content=content, stop_reason=self.owner.stop_reason, model=request["model"],
                                     usage=types.SimpleNamespace(input_tokens=self.owner.input_tokens, output_tokens=40))


class FakeSDK:
    """Stands in for `import anthropic`; records what would have been sent."""

    def __init__(self):
        self.requests = []
        self.counted = []
        self.input_tokens = 120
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
        assert reply.json()["cost_usd"] > 0, "the API reports what the request cost"
        assert KEY not in reply.text
        opus = client.post("/office/draft", json={"kind": "document", "prompt": "memo", "provider": "claude"},
                           headers={**session, "X-Arxship-Anthropic-Key": KEY, "X-Arxship-Claude-Model": "claude-opus-5-5",
                                    "X-Arxship-Claude-Budget": "0.50;0.00001"})
        assert opus.status_code == 402 and "monthly" in opus.json()["detail"], opus.text
        assert opus.json()["cost_usd"] == 0, "refused before sending: nothing spent"
        sdk.reply = '{"title": ""}'
        failed = client.post("/office/draft", json={"kind": "document", "prompt": "memo", "provider": "claude"},
                             headers={**session, "X-Arxship-Anthropic-Key": KEY})
        assert failed.status_code == 422, failed.text
        assert failed.json()["cost_usd"] > 0, "three paid tries are reported even when the draft fails"
    finally:
        sys.modules.pop("anthropic", None)
        vault.close()


def the_model_is_chosen_per_request_and_priced_from_the_table():
    from app.services.ai_providers import pricing
    from app.services.ai_providers.keys import claude_model

    assert pricing.PRICES_CHECKED == "2026-10-27"
    assert pricing.price("claude-sonnet-5-5") == (2.0, 10.0)
    assert pricing.price("claude-opus-5-5") == (4.0, 20.0)
    assert pricing.cost_usd("claude-sonnet-5-5", 1_000_000, 100_000) == 3.0
    # The window shows the same prices and date (src/claudeBudget.ts).
    import pathlib
    import re

    window = (pathlib.Path(__file__).parent.parent / "src" / "claudeBudget.ts").read_text()
    assert f'PRICES_CHECKED = "{pricing.PRICES_CHECKED}"' in window
    shown = {m[0]: (float(m[1]), float(m[2])) for m in re.findall(r'id: "([^"]+)", name: "[^"]+", input: ([\d.]+), output: ([\d.]+)', window)}
    assert shown == pricing.PRICES, shown
    sdk = FakeSDK()
    sys.modules["anthropic"] = sdk.module
    token = claude_model.set("claude-opus-5-5")
    try:
        with_key(KEY, lambda: asyncio.run(claude().generate("s", "p")))
        assert sdk.requests[0]["model"] == "claude-opus-5-5"
        claude_model.set("claude-made-up")
        with_key(KEY, lambda: asyncio.run(claude().generate("s", "p")))
        assert sdk.requests[1]["model"] == "claude-sonnet-5-5", "an unknown model falls back to Sonnet"
    finally:
        claude_model.reset(token)
        sys.modules.pop("anthropic", None)


def a_request_over_budget_is_refused_before_it_is_sent():
    from app.services.ai_providers.keys import claude_budget, last_cost

    sdk = FakeSDK()
    sys.modules["anthropic"] = sdk.module
    try:
        # 120 input tokens at $2/M plus at most 4096 output tokens at $10/M = $0.04120.
        budget = claude_budget.set((0.04, 10.0))
        try:
            with_key(KEY, lambda: asyncio.run(claude().generate("s", "p")))
        except ProviderError as error:
            assert "up to $0.04" in str(error) and "limit of $0.04" in str(error), str(error)
        else:
            raise AssertionError("a request over the per-request limit was sent")
        finally:
            claude_budget.reset(budget)
        assert sdk.requests == [], "nothing was sent"
        assert len(sdk.counted) == 1, "tokens were counted first (free)"

        budget = claude_budget.set((0.50, 0.01))
        try:
            with_key(KEY, lambda: asyncio.run(claude().generate("s", "p")))
        except ProviderError as error:
            assert "monthly" in str(error)
        else:
            raise AssertionError("a request over the monthly limit was sent")
        finally:
            claude_budget.reset(budget)

        budget = claude_budget.set((0.50, 10.0))
        cost = last_cost.set(None)
        try:
            async def generate_and_read_cost():
                await claude().generate("s", "p")
                return last_cost.get()

            spent = with_key(KEY, lambda: asyncio.run(generate_and_read_cost()))
            assert abs(spent - (120 * 2 + 40 * 10) / 1_000_000) < 1e-12, "the real cost from usage"
        finally:
            claude_budget.reset(budget)
            last_cost.reset(cost)

        # Retries in one request add up, and count against its limit:
        # $0.0412 worst case fits $0.0415 once, not after $0.00064 is spent.
        budget = claude_budget.set((0.0415, 10.0))
        try:
            async def retry_twice():
                await claude().generate("s", "p")
                first = last_cost.get()
                try:
                    await claude().generate("s", "p")
                except ProviderError as error:
                    return first, str(error)
                return first, None

            first, refused = with_key(KEY, lambda: asyncio.run(retry_twice()))
            assert first > 0 and refused and "per-request" in refused, refused
        finally:
            claude_budget.reset(budget)
    finally:
        sys.modules.pop("anthropic", None)


check("the environment never configures Claude", the_environment_never_configures_claude)
check("the model is chosen per request and priced from the table", the_model_is_chosen_per_request_and_priced_from_the_table)
check("a request over budget is refused before it is sent", a_request_over_budget_is_refused_before_it_is_sent)
check("a key without the SDK is 'Not installed'", a_key_without_the_sdk_is_not_installed)
check("a structured request carries the schema, model and fallbacks", a_structured_request_has_the_schema_model_and_fallbacks)
check("failures and refusals never echo the key", failures_and_refusals_never_echo_the_key)
check("the key header reaches only that request", the_key_header_reaches_only_that_request)
print(f"\n{passed} Claude provider tests passed (fake SDK, no API calls)")
