/**
 * F4-M2: Claude's prices, the spending limits, and the privacy preview shown
 * before anything goes to Anthropic. Pure: main.ts renders it.
 *
 * Prices are USD per million tokens from Anthropic's pricing page, checked on
 * PRICES_CHECKED. They must match backend/app/services/ai_providers/pricing.py
 * (a test compares them); update both, and the date, together.
 */

export const PRICES_CHECKED = "2026-10-27";
export const PRICES_SOURCE = "https://platform.claude.com/docs/en/about-claude/pricing";

export type ClaudeModel = { id: string; name: string; input: number; output: number };

/** Sonnet first: the default. */
export const CLAUDE_MODELS: ClaudeModel[] = [
  { id: "claude-sonnet-5-5", name: "Claude Sonnet 5.5", input: 2.0, output: 10.0 },
  { id: "claude-opus-5-5", name: "Claude Opus 5.5", input: 4.0, output: 20.0 },
];

/** What Rust keeps in the vault (`ai_budget_status`). */
export type AiBudget = {
  per_request_usd: number;
  monthly_usd: number;
  model: string;
  month: string;
  spent_usd: number;
};

export type ClaudeTask = "ask" | "template" | "fill";

/** The API always allows this many output tokens per try. */
const MAX_OUTPUT_TOKENS = 4096;
const MAX_PER_REQUEST = 100;
const MAX_MONTHLY = 10_000;
const PREVIEW_CHARS = 300;

const money = (usd: number) => `$${usd.toFixed(2)}`;

export function claudeModel(id: string): ClaudeModel {
  return CLAUDE_MODELS.find((model) => model.id === id) ?? CLAUDE_MODELS[0];
}

export function priceText(model: ClaudeModel): string {
  return `${model.name}: ${money(model.input)} input / ${money(model.output)} output per million tokens`;
}

export function budgetText(budget: AiBudget): string {
  const left = Math.max(0, budget.monthly_usd - budget.spent_usd);
  return `Spent in ${budget.month}: ${money(budget.spent_usd)} of ${money(budget.monthly_usd)} (${money(left)} left).`;
}

function amount(text: string): number {
  const cleaned = text.trim().replace(",", ".");
  return /^\d+(\.\d+)?$/.test(cleaned) ? Number(cleaned) : NaN;
}

/** The limits typed in Settings, checked as Rust checks them. */
export function checkLimits(perRequest: string, monthly: string): { perRequest: number; monthly: number } | { error: string } {
  const per = amount(perRequest);
  const month = amount(monthly);
  if (!(per > 0 && per <= MAX_PER_REQUEST)) return { error: `The per-request limit must be more than $0 and at most $${MAX_PER_REQUEST}.` };
  if (!(month > 0 && month <= MAX_MONTHLY)) return { error: `The monthly limit must be more than $0 and at most $${MAX_MONTHLY}.` };
  if (per > month) return { error: "The per-request limit cannot be above the monthly limit." };
  return { perRequest: per, monthly: month };
}

/**
 * A worst-case estimate: every try reads the whole input (about three
 * characters a token, plus ARXSHIP's instructions) and writes the most
 * output allowed. The API's own count, made before sending, is the one
 * that enforces the limits.
 */
export function estimateMaxCost(modelId: string, inputChars: number, tries: number, overheadTokens = 1500): number {
  const model = claudeModel(modelId);
  const input = Math.ceil(inputChars / 3) + overheadTokens;
  return (tries * (input * model.input + MAX_OUTPUT_TOKENS * model.output)) / 1_000_000;
}

const TASKS: Record<ClaudeTask, { tries: number; overhead: number; sends: string[] }> = {
  ask: {
    tries: 1,
    overhead: 6000,
    sends: [
      "Your question.",
      "Up to 5 short excerpts from indexed files in this scope, picked by the search on this Mac.",
      "If it asks for a file change: the text of up to 8 files it uses as sources.",
    ],
  },
  template: {
    tries: 3,
    overhead: 1500,
    sends: ["Your request (nothing from your files)."],
  },
  fill: {
    tries: 3,
    overhead: 3000,
    sends: [
      "Your request.",
      "The names of the places to fill and the text around each one. The file itself stays on this Mac.",
    ],
  },
};

export type ClaudePreview = { title: string; lines: string[]; blocked: string | null };

export function claudePreview(
  task: ClaudeTask,
  options: { prompt: string; model: string; perRequest: number; remaining: number },
): ClaudePreview {
  const spec = TASKS[task];
  const model = claudeModel(options.model);
  const prompt = options.prompt.trim();
  const shown = prompt.length > PREVIEW_CHARS ? `${prompt.slice(0, PREVIEW_CHARS)}…` : prompt;
  const estimate = Math.min(estimateMaxCost(model.id, prompt.length, spec.tries, spec.overhead), options.perRequest);
  const lines = [
    "Anthropic receives:",
    ...spec.sends.map((line) => `• ${line}`),
    `Request: “${shown}”`,
    `Model: ${model.name}.`,
    `Cost: up to about ${money(estimate)}, never more than your ${money(options.perRequest)} per request limit. ${money(Math.max(0, options.remaining))} left this month.`,
    "Your API key is sent only to Anthropic. Nothing else from your vault is sent.",
  ];
  const blocked = options.remaining <= 0 ? "Your monthly Claude limit is used up. Raise it in Settings or use Ollama." : null;
  return { title: "Send to Claude (Anthropic)?", lines, blocked };
}
