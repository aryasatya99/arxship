# Claude as an AI provider (F4-M1/M2)

Status on 2026-10-27: built and tested **only with fake clients**. No request
has been sent to the real Anthropic API and nothing has been billed. Testing
with a real key is pending until there is a budget for it.

## The key

- Entered in Settings → AI Providers. Rust stores it in the macOS login
  keychain (service "ARXSHIP AI Provider", account "claude") through
  `/usr/bin/security`, with the key on stdin, never on a command line.
- The window only learns whether a key is saved and its last four
  characters. Saving and removing write one audit line naming the provider.
- `ANTHROPIC_API_KEY` in the environment or `.env` is ignored.
- Rust adds the key as the header `X-Arxship-Anthropic-Key` only to loopback
  API calls whose payload chose `"provider": "claude"`. The API reads it into
  a per-request context variable and never stores or logs it.

## Status in the window

The API's public provider list cannot know about a keychain key. The window
combines it with Rust's answer: Claude is usable only with a saved key and
the `anthropic` package installed in the API ("Ready (not tested)"); with a
key but no package it says "Key saved; SDK not installed"; otherwise "Not
configured". Ollama stays the default.

## Model, prices and limits (F4-M2)

- Settings → AI Providers picks the model: **Claude Sonnet 5.5**
  (`claude-sonnet-5-5`, the default) or **Claude Opus 5.5**
  (`claude-opus-5-5`).
- Prices, USD per million tokens (input / output), from
  https://platform.claude.com/docs/en/about-claude/pricing, **checked
  2026-10-27**: Sonnet 5.5 $2 / $10, Opus 5.5 $4 / $20. They live in
  `backend/app/services/ai_providers/pricing.py` and
  `src/claudeBudget.ts`; a backend test checks that both say the same, with
  the same date. Update both, and the date, from that page.
- Limits: **$0.50 per request** and **$10 per month** by default, both
  changeable in Settings (per request up to $100, monthly up to $10,000,
  never per request above monthly). Rust keeps them, the model and the
  month's spending in the vault (`metadata/ai-budget.json`); a new month
  (UTC) starts from zero. Changes are audited (`ai_budget`, numbers and the
  model only).
- With the key, Rust sends `X-Arxship-Claude-Model` and
  `X-Arxship-Claude-Budget: <per request>;<left this month>`. If the limits
  cannot be read it sends `0;0`, so the API refuses rather than spends.
- Before each call the API counts the input tokens (free) and refuses with
  402 if the worst case (that input, plus every allowed output token, plus
  what earlier tries of the same request already cost) is over either limit.
  The message says which limit and by how much.
- Every reply that used Claude carries `cost_usd` (from the reply's token
  usage), also on a failure after paid tries; Ask sends it in its `done`
  event. Rust adds it to the month's spending.

## Privacy preview

When Claude is the chosen model, Ask, New from Template and Fill with AI
first show what Anthropic will receive (the request; for Ask, up to 5
excerpts, or the source files of a file change; for Fill, the place names
and the text around them, not the file), the model, and an estimated
maximum cost. The person can send it, **use Ollama instead** for that one
request, or cancel. With the month's limit used up, only Ollama or Cancel
is offered.

## Not yet verified (needs a real key)

- That the request shape (`client.beta.messages.create` with
  `output_config.format` = JSON schema, the `server-side-fallback-2026-07-01`
  beta and `fallbacks="default"`) is accepted by the API.
- Streaming Ask answers through Claude.
- Real token counts, cost estimates and refusals.
- That the token count and the per-request and monthly checks match what
  Anthropic actually bills; the estimate in the preview is rough (about
  three characters a token).
