export interface TokenBalance {
  readonly token: string;
  readonly balance: string;
  readonly updatedEventId: string;
}

export interface LedgerAccount {
  readonly accountId: string;
  readonly muxedAddress: string;
  readonly owner?: string | null;
  readonly status?: string;
  readonly label?: string | null;
  readonly operator?: string | null;
  readonly splitEnabled?: boolean;
  readonly balances: readonly TokenBalance[];
}

export interface LedgerEvent {
  readonly id: string;
  readonly name: string;
  readonly decoded: Record<string, unknown>;
}

export interface IndexerHealth {
  readonly scope: { readonly treasury: string; readonly network?: string };
  readonly lastPollError: string | null;
}

export class IndexerError extends Error {
  constructor(message: string, readonly status?: number) {
    super(message);
    this.name = "IndexerError";
  }
}

export type Fetcher = (input: string, init?: RequestInit) => Promise<Response>;

export class IndexerClient {
  private readonly base: string;

  constructor(baseUrl: string, private readonly fetcher: Fetcher = (url, init) => fetch(url, init)) {
    const trimmed = baseUrl.trim().replace(/\/+$/, "");
    if (!/^https?:\/\//.test(trimmed)) throw new IndexerError("Indexer URL must start with http:// or https://");
    this.base = trimmed;
  }

  private async get<T>(path: string): Promise<T> {
    let response: Response;
    try {
      response = await this.fetcher(`${this.base}${path}`, { headers: { accept: "application/json" } });
    } catch (error) {
      throw new IndexerError(`Indexer unreachable: ${(error as Error).message}`);
    }
    if (!response.ok) {
      let detail = response.statusText;
      try {
        const body = (await response.json()) as { error?: string };
        if (body.error) detail = body.error;
      } catch {
        /* body was not JSON */
      }
      throw new IndexerError(detail || `HTTP ${response.status}`, response.status);
    }
    return (await response.json()) as T;
  }

  health(): Promise<IndexerHealth> {
    return this.get("/health");
  }

  /** Follows cursors until every account is loaded, capped to avoid runaway loops. */
  async allAccounts(pageSize = 200, maxPages = 50): Promise<LedgerAccount[]> {
    const out: LedgerAccount[] = [];
    let after = "0";
    for (let page = 0; page < maxPages; page++) {
      const { accounts } = await this.get<{ accounts: LedgerAccount[] }>(
        `/v1/accounts?after=${encodeURIComponent(after)}&limit=${pageSize}`,
      );
      out.push(...accounts);
      const last = accounts[accounts.length - 1];
      if (accounts.length < pageSize || !last) break;
      after = last.accountId;
    }
    return out;
  }

  account(id: string): Promise<LedgerAccount> {
    return this.get(`/v1/accounts/${encodeURIComponent(id)}`);
  }

  async accountEvents(id: string, limit = 50): Promise<LedgerEvent[]> {
    const { events } = await this.get<{ events: LedgerEvent[] }>(
      `/v1/accounts/${encodeURIComponent(id)}/events?limit=${limit}`,
    );
    return events;
  }
}

/** Formats a stroops-scale integer string with `decimals` fractional digits. */
export function formatAmount(raw: string, decimals = 7): string {
  if (!/^-?\d+$/.test(raw)) return raw;
  const negative = raw.startsWith("-");
  const digits = (negative ? raw.slice(1) : raw).padStart(decimals + 1, "0");
  const whole = digits.slice(0, digits.length - decimals);
  const fraction = digits.slice(digits.length - decimals).replace(/0+$/, "");
  return `${negative ? "-" : ""}${whole}${fraction ? `.${fraction}` : ""}`;
}

/** Parses a decimal amount into its integer representation, rejecting excess precision. */
export function parseAmount(text: string, decimals = 7): bigint {
  const match = /^(\d+)(?:\.(\d+))?$/.exec(text.trim());
  if (!match) throw new RangeError("Amount must be a positive decimal number");
  const [, whole = "0", fraction = ""] = match;
  if (fraction.length > decimals) throw new RangeError(`Amount supports at most ${decimals} decimal places`);
  const value = BigInt(whole) * 10n ** BigInt(decimals) + BigInt(fraction.padEnd(decimals, "0"));
  if (value <= 0n) throw new RangeError("Amount must be greater than zero");
  return value;
}
