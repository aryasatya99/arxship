import {
  CLAUDE_MODELS,
  PRICES_CHECKED,
  budgetText,
  checkLimits,
  claudePreview,
  estimateMaxCost,
  priceText,
} from "./claudeBudget.ts";

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

// backend/test_claude_provider.py checks these against pricing.py.
assert(PRICES_CHECKED === "2026-10-27", "the date prices were checked");
assert(CLAUDE_MODELS[0].id === "claude-sonnet-5-5", "Sonnet first (the default)");
assert(priceText(CLAUDE_MODELS[0]).includes("$2.00") && priceText(CLAUDE_MODELS[0]).includes("$10.00"), priceText(CLAUDE_MODELS[0]));

const budget = { per_request_usd: 0.5, monthly_usd: 10, model: "claude-sonnet-5-5", month: "2026-10", spent_usd: 1.234 };
assert(budgetText(budget) === "Spent in 2026-10: $1.23 of $10.00 ($8.77 left).", budgetText(budget));

assert(JSON.stringify(checkLimits("0.50", "10")) === JSON.stringify({ perRequest: 0.5, monthly: 10 }), "plain numbers");
assert(JSON.stringify(checkLimits(" 1,25 ", "20")) === JSON.stringify({ perRequest: 1.25, monthly: 20 }), "a comma decimal");
for (const [per, monthly] of [["0", "10"], ["-1", "10"], ["abc", "10"], ["0.5", ""], ["101", "200"], ["0.5", "10001"], ["2", "1"]]) {
  assert("error" in checkLimits(per, monthly), `refused: ${per} / ${monthly}`);
}

// Worst case: every try reads the whole input and writes 4096 tokens.
const sonnet = estimateMaxCost("claude-sonnet-5-5", 3000, 3);
assert(Math.abs(sonnet - 3 * ((1000 + 1500) * 2 + 4096 * 10) / 1_000_000) < 1e-9, String(sonnet));
assert(estimateMaxCost("claude-opus-5-5", 3000, 1) > estimateMaxCost("claude-sonnet-5-5", 3000, 1), "Opus costs more");

const ask = claudePreview("ask", { prompt: "Apa isi kontrak?", model: "claude-sonnet-5-5", perRequest: 0.5, remaining: 8.77 });
assert(ask.title === "Send to Claude (Anthropic)?", ask.title);
assert(ask.lines.some((line) => line.includes("Apa isi kontrak?")), "the question is shown");
assert(ask.lines.some((line) => line.includes("excerpts")), "Ask sends excerpts");
assert(ask.lines.some((line) => line.includes("Claude Sonnet 5.5")), "the model is named");
assert(ask.lines.some((line) => /up to about \$0\.\d\d/.test(line)), ask.lines.join("\n"));
assert(ask.lines.some((line) => line.includes("$0.50 per request")), "the limit is named");

const fill = claudePreview("fill", { prompt: "Isi nama", model: "claude-opus-5-5", perRequest: 0.5, remaining: 8.77 });
assert(fill.lines.some((line) => line.includes("stays on this Mac")), "the file itself is not sent");
const overMonth = claudePreview("template", { prompt: "x", model: "claude-sonnet-5-5", perRequest: 0.5, remaining: 0 });
assert(overMonth.blocked === "Your monthly Claude limit is used up. Raise it in Settings or use Ollama.", String(overMonth.blocked));
const longPrompt = claudePreview("template", { prompt: "y".repeat(1000), model: "claude-sonnet-5-5", perRequest: 0.5, remaining: 5 });
assert(longPrompt.lines.every((line) => line.length < 400), "a long request is shortened in the preview");

console.log("claude budget tests passed");
