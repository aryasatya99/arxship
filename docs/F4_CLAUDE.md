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

## Not yet verified (needs a real key)

- That the request shape (`client.beta.messages.create` with
  `output_config.format` = JSON schema, the `server-side-fallback-2026-07-01`
  beta and `fallbacks="default"`) is accepted by the API.
- Streaming Ask answers through Claude.
- Real token counts, cost estimates and refusals.
