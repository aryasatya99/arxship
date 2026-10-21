interface AbortSignal {
  addEventListener(type: string, listener: () => void): void;
}

declare class AbortController {
  readonly signal: AbortSignal;
  abort(): void;
}

declare function setTimeout(handler: () => void, timeout: number): number;
declare function clearTimeout(handle: number): void;

declare class URL {
  constructor(input: string);
  readonly pathname: string;
  readonly searchParams: {
    set(name: string, value: string): void;
  };
  toString(): string;
}
