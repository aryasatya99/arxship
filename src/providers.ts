/**
 * Ask ARXSHIP model providers, as reported by the local API. The frontend
 * only ever sees id, name, model, and status; credentials stay server-side.
 */

export type ProviderId = "claude" | "chatgpt" | "gemini" | "ollama";

export type ProviderStatus = {
  id: ProviderId;
  name: string;
  model: string;
  available: boolean;
  status: string;
};

export const DEFAULT_PROVIDER: ProviderId = "ollama";

const IDS = new Set<string>(["claude", "chatgpt", "gemini", "ollama"]);

export function isProviderId(value: unknown): value is ProviderId {
  return typeof value === "string" && IDS.has(value);
}

/** Known providers only, with display text kept short and plain. */
export function parseProviders(body: unknown): ProviderStatus[] {
  const list = (body as { providers?: unknown } | null)?.providers;
  if (!Array.isArray(list)) return [];

  return list.flatMap((raw): ProviderStatus[] => {
    const entry = raw as Record<string, unknown>;
    if (!isProviderId(entry.id) || typeof entry.name !== "string") return [];
    return [
      {
        id: entry.id,
        name: entry.name.slice(0, 40),
        model: typeof entry.model === "string" ? entry.model.slice(0, 80) : "",
        available: entry.available === true,
        status: typeof entry.status === "string" ? entry.status.slice(0, 40) : "Unavailable",
      },
    ];
  });
}

/** The remembered choice if it still exists, otherwise the local default. Never a silent switch. */
export function chooseProvider(remembered: string | null): ProviderId {
  return isProviderId(remembered) ? remembered : DEFAULT_PROVIDER;
}

export function providerName(id: ProviderId, statuses: ProviderStatus[]): string {
  return statuses.find((status) => status.id === id)?.name ?? (id === "ollama" ? "Ollama Local" : id);
}

/** One menu row: available providers show their model, others their state. */
export function providerMenuDetail(status: ProviderStatus): string {
  return status.available ? status.model : status.status;
}

/** Shown when the chosen provider could not answer. Names the provider; points to the switch. */
export function providerFailureMessage(id: ProviderId, statuses: ProviderStatus[], detail: string): string {
  const name = providerName(id, statuses);
  const safe = /^[A-Za-z0-9 .,'-]{1,90}$/.test(detail) ? detail : `${name} is unavailable.`;
  // Only a failure of the chosen model is fixed by choosing another one.
  return safe.startsWith(name) ? `${safe} Choose another model from the menu above.` : safe;
}
