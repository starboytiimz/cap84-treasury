import { decodeStrkey, encodeScValBase64, scSymbol } from "@cap84-treasury/sdk";
import type { RpcEventEnvelope } from "@cap84-treasury/sdk";

export interface IndexScope {
  networkPassphrase: string;
  treasury: string;
  tokens: string[];
  startLedger: number;
}

export interface LedgerEvent extends RpcEventEnvelope {
  id: string;
  ledger: number;
  ledgerClosedAt: string;
  txHash: string;
  contractId: string;
  type: "contract";
}

export interface EventPage {
  events: LedgerEvent[];
  cursor: string;
  latestLedger: number;
  oldestLedger: number;
}

export function normalizeScope(scope: IndexScope): IndexScope {
  const tokens = [...new Set(scope.tokens)].sort();
  for (const address of [scope.treasury, ...tokens]) {
    if (decodeStrkey(address).kind !== "contract") throw new Error("Expected a contract address");
  }
  if (tokens.includes(scope.treasury) || tokens.length > 20) throw new Error("Configure up to 20 distinct token contracts, excluding the treasury");
  if (!scope.networkPassphrase || !Number.isSafeInteger(scope.startLedger) || scope.startLedger < 1) {
    throw new Error("Network passphrase and positive start ledger are required");
  }
  return { networkPassphrase: scope.networkPassphrase, treasury: scope.treasury, tokens, startLedger: scope.startLedger };
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function positiveLedger(value: unknown): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value > 0;
}

function parseEvent(value: unknown): LedgerEvent {
  if (!isRecord(value) || typeof value.id !== "string" || !/^\d{19}-\d{10}$/.test(value.id)
    || !positiveLedger(value.ledger) || Number(BigInt(value.id.slice(0, 19)) >> 32n) !== value.ledger
    || typeof value.ledgerClosedAt !== "string" || !Number.isFinite(Date.parse(value.ledgerClosedAt))
    || typeof value.txHash !== "string" || !/^[a-fA-F0-9]{64}$/.test(value.txHash)
    || typeof value.contractId !== "string" || value.type !== "contract"
    || !Array.isArray(value.topic) || !value.topic.every((topic) => typeof topic === "string")
    || typeof value.value !== "string") {
    throw new Error("Invalid RPC event envelope");
  }
  return { id: value.id, ledger: value.ledger, ledgerClosedAt: value.ledgerClosedAt,
    txHash: value.txHash.toLowerCase(), contractId: value.contractId, type: value.type,
    topic: value.topic as string[], value: value.value };
}

export class SorobanRpc {
  readonly scope: IndexScope;

  constructor(readonly url: string, scope: IndexScope, readonly limit = 1000) {
    this.scope = normalizeScope(scope);
    if (!Number.isInteger(limit) || limit < 1 || limit > 10000) throw new Error("Invalid page limit");
  }

  private async call(method: string, params: object): Promise<Record<string, unknown>> {
    const response = await fetch(this.url, {
      method: "POST", headers: { "content-type": "application/json" },
      body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
      signal: AbortSignal.timeout(30_000),
    });
    if (!response.ok) throw new Error(`RPC HTTP status ${response.status}`);
    const body: unknown = await response.json();
    if (!isRecord(body) || body.id !== 1 || body.jsonrpc !== "2.0") throw new Error("Invalid RPC response");
    if (body.error) throw new Error(`RPC ${method}: ${JSON.stringify(body.error)}`);
    if (!isRecord(body.result)) throw new Error("Missing RPC result");
    return body.result;
  }

  async verifyNetwork(): Promise<void> {
    const result = await this.call("getNetwork", {});
    if (result.passphrase !== this.scope.networkPassphrase) throw new Error("RPC network passphrase mismatch");
  }

  async getEvents(cursor: string | null): Promise<EventPage> {
    const filters = [{ type: "contract", contractIds: [this.scope.treasury] }];
    const tokenFilters = [];
    for (let index = 0; index < this.scope.tokens.length; index += 5) {
      tokenFilters.push({ type: "contract", contractIds: this.scope.tokens.slice(index, index + 5),
        topics: [[encodeScValBase64(scSymbol("transfer")), "**"]] });
    }
    const result = await this.call("getEvents", {
      ...(cursor === null ? { startLedger: this.scope.startLedger } : {}),
      filters: [...filters, ...tokenFilters], xdrFormat: "base64",
      pagination: { limit: this.limit, ...(cursor === null ? {} : { cursor }) },
    });
    if (!Array.isArray(result.events) || typeof result.cursor !== "string" || !result.cursor
      || !positiveLedger(result.latestLedger) || !positiveLedger(result.oldestLedger)
      || result.oldestLedger > result.latestLedger) throw new Error("Invalid RPC event page");
    if (cursor === null && this.scope.startLedger < result.oldestLedger) throw new Error("Start ledger is outside RPC history");
    return { events: result.events.map(parseEvent), cursor: result.cursor,
      latestLedger: result.latestLedger, oldestLedger: result.oldestLedger };
  }
}
