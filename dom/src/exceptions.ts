const CODES: Record<string, number> = { NotFoundError: 8, AbortError: 20, QuotaExceededError: 22, TimeoutError: 23 };

export class DOMException extends Error {
  readonly code: number;
  constructor(message = '', name = 'Error') {
    super(message);
    Object.defineProperty(this, 'name', { value: name });
    this.code = CODES[name] ?? 0;
  }
}
