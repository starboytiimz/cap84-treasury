import { DatabaseSync } from "node:sqlite";
import { classifyInboundTokenTransfer, decodeSep41TransferEvent, decodeTreasuryEvent, toMuxedContract } from "@cap84-treasury/sdk";
import type { DecodedTreasuryEvent } from "@cap84-treasury/sdk";
import { normalizeScope } from "./rpc.js";
import type { EventPage, IndexScope, LedgerEvent } from "./rpc.js";

function json(value: unknown): string {
  return JSON.stringify(value, (_key, item: unknown) => {
    if (typeof item === "bigint") return item.toString();
    if (item instanceof Uint8Array) return Buffer.from(item).toString("hex");
    return item;
  });
}

interface Checkpoint {
  cursor: string | null;
  lastEventId: string | null;
  lastEventLedger: number | null;
  latestLedger: number | null;
  oldestLedger: number | null;
}

export class EventStore {
  readonly scope: IndexScope;
  private readonly db: DatabaseSync;

  constructor(path: string, scope: IndexScope) {
    this.scope = normalizeScope(scope);
    this.db = new DatabaseSync(path);
    try {
      this.db.exec(`
        PRAGMA journal_mode = WAL;
        PRAGMA busy_timeout = 5000;
        PRAGMA foreign_keys = ON;
        CREATE TABLE IF NOT EXISTS metadata (id INTEGER PRIMARY KEY CHECK (id = 1), scope TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS checkpoint (
          id INTEGER PRIMARY KEY CHECK (id = 1), cursor TEXT, lastEventId TEXT,
          lastEventLedger INTEGER, latestLedger INTEGER, oldestLedger INTEGER
        );
        CREATE TABLE IF NOT EXISTS events (
          id TEXT PRIMARY KEY, ledger INTEGER NOT NULL, txHash TEXT NOT NULL,
          contractId TEXT NOT NULL, name TEXT NOT NULL, raw TEXT NOT NULL, decoded TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS event_accounts (
          event_id TEXT REFERENCES events(id), account_id TEXT, PRIMARY KEY (event_id, account_id)
        );
        CREATE INDEX IF NOT EXISTS account_events ON event_accounts(account_id, event_id);
        CREATE TABLE IF NOT EXISTS accounts (
          account_id TEXT PRIMARY KEY, state TEXT NOT NULL, updatedEventId TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS balances (
          account_id TEXT REFERENCES accounts(account_id), token TEXT, balance TEXT NOT NULL,
          updatedEventId TEXT NOT NULL, PRIMARY KEY (account_id, token)
        );
      `);
      this.db.prepare("INSERT OR IGNORE INTO metadata VALUES (1, ?)").run(json(this.scope));
      if (this.db.prepare("SELECT scope FROM metadata WHERE id = 1").get()?.scope !== json(this.scope)) {
        throw new Error("Database indexing scope mismatch");
      }
      this.db.exec("INSERT OR IGNORE INTO checkpoint (id) VALUES (1)");
    } catch (error) {
      this.db.close();
      throw error;
    }
  }

  close(): void { this.db.close(); }

  checkpoint(): Checkpoint {
    return this.db.prepare("SELECT cursor, lastEventId, lastEventLedger, latestLedger, oldestLedger FROM checkpoint WHERE id = 1").get() as unknown as Checkpoint;
  }

  applyPage(expectedCursor: string | null, page: EventPage): void {
    this.db.exec("BEGIN IMMEDIATE");
    try {
      const checkpoint = this.checkpoint();
      if (checkpoint.cursor !== expectedCursor) throw new Error("Checkpoint changed while fetching page");
      if (checkpoint.latestLedger !== null && page.latestLedger < checkpoint.latestLedger) throw new Error("RPC ledger regressed");
      let lastId = checkpoint.lastEventId;
      let lastLedger = checkpoint.lastEventLedger;
      let previousId: string | null = null;
      for (const event of page.events) {
        if (previousId !== null && event.id < previousId) throw new Error("RPC events are out of order");
        previousId = event.id;
        if (event.ledger < this.scope.startLedger || event.ledger > page.latestLedger) throw new Error("Event outside ledger range");
        const existing = this.db.prepare("SELECT raw FROM events WHERE id = ?").get(event.id);
        if (existing) {
          if (existing.raw !== json(event)) throw new Error(`Conflicting event ${event.id}`);
          continue;
        }
        const isTreasury = event.contractId === this.scope.treasury;
        if (!isTreasury && !this.scope.tokens.includes(event.contractId)) throw new Error("Unexpected event contract");
        const transfer = isTreasury ? undefined : decodeSep41TransferEvent(event);
        if (!isTreasury && (!transfer || transfer.amount < 0n)) throw new Error(`Invalid token transfer ${event.id}`);
        const inbound = transfer && classifyInboundTokenTransfer(this.scope.treasury, transfer);
        if (lastId !== null && event.id <= lastId) {
          if (inbound?.kind === "unrelated") continue;
          throw new Error(`Unseen event before checkpoint: ${event.id}`);
        }
        if (isTreasury) {
          const decoded = decodeTreasuryEvent(event, this.scope.treasury);
          this.insertEvent(event, decoded.eventName, decoded);
          this.project(event.id, decoded);
        } else if (inbound && inbound.kind !== "unrelated") {
          this.insertEvent(event, "inbound_transfer", { ...transfer, classification: inbound.kind });
          if (inbound.kind === "muxed_subaccount_transfer") this.link(event.id, inbound.accountId);
        }
        lastId = event.id;
        lastLedger = event.ledger;
      }
      if (lastId !== checkpoint.lastEventId && page.cursor === expectedCursor) throw new Error("RPC cursor did not advance");
      this.db.prepare("UPDATE checkpoint SET cursor = ?, lastEventId = ?, lastEventLedger = ?, latestLedger = ?, oldestLedger = ? WHERE id = 1")
        .run(page.cursor, lastId, lastLedger, page.latestLedger, page.oldestLedger);
      this.db.exec("COMMIT");
    } catch (error) {
      this.db.exec("ROLLBACK");
      throw error;
    }
  }

  private insertEvent(event: LedgerEvent, name: string, decoded: unknown): void {
    this.db.prepare("INSERT INTO events VALUES (?, ?, ?, ?, ?, ?, ?)")
      .run(event.id, event.ledger, event.txHash, event.contractId, name, json(event), json(decoded));
  }

  private link(eventId: string, accountId: bigint): void {
    this.db.prepare("INSERT OR IGNORE INTO event_accounts VALUES (?, ?)").run(eventId, accountId.toString());
  }

  private account(eventId: string, id: bigint, patch: object = {}): void {
    const key = id.toString();
    const previous = this.db.prepare("SELECT state FROM accounts WHERE account_id = ?").get(key);
    const state = previous ? JSON.parse(String(previous.state)) : {};
    this.db.prepare(`INSERT INTO accounts VALUES (?, ?, ?) ON CONFLICT(account_id)
      DO UPDATE SET state = excluded.state, updatedEventId = excluded.updatedEventId`)
      .run(key, json({ ...state, ...patch }), eventId);
    this.link(eventId, id);
  }

  private balance(eventId: string, id: bigint, token: string, amount: bigint): void {
    if (amount < 0n) throw new Error("Negative treasury balance");
    this.account(eventId, id);
    this.db.prepare(`INSERT INTO balances VALUES (?, ?, ?, ?) ON CONFLICT(account_id, token)
      DO UPDATE SET balance = excluded.balance, updatedEventId = excluded.updatedEventId`)
      .run(id.toString(), token, amount.toString(), eventId);
  }

  private project(id: string, event: DecodedTreasuryEvent): void {
    switch (event.eventName) {
      case "account_opened":
        this.account(id, event.accountId, { owner: event.owner, status: "Active", label: null, operator: null, splitEnabled: false });
        break;
      case "account_transferred":
        this.account(id, event.accountId, { owner: event.newOwner, status: "Active", operator: null, splitEnabled: false });
        break;
      case "account_label_updated":
        this.account(id, event.accountId, { label: event.label ?? null });
        break;
      case "operator_updated":
        this.account(id, event.accountId, { operator: event.operator ?? null });
        break;
      case "account_status_changed":
        this.account(id, event.accountId, { status: event.status, ...(event.status === "Closed" ? { operator: null, splitEnabled: false } : {}) });
        break;
      case "split_rule_updated":
        this.account(id, event.accountId, { splitEnabled: event.enabled });
        break;
      case "deposited":
      case "withdrawn":
      case "attributed":
      case "attributed_with_ref":
        this.balance(id, event.accountId, event.token, event.balance);
        break;
      case "internal_transferred":
        this.balance(id, event.fromAccountId, event.token, event.fromBalance);
        this.balance(id, event.toAccountId, event.token, event.toBalance);
        break;
      default:
        if ("accountId" in event) this.account(id, event.accountId);
    }
  }

  getAccount(id: string) {
    const row = this.db.prepare("SELECT state, updatedEventId FROM accounts WHERE account_id = ?").get(id);
    if (!row) return undefined;
    return { accountId: id, muxedAddress: toMuxedContract(this.scope.treasury, BigInt(id)),
      ...JSON.parse(String(row.state)), updatedEventId: row.updatedEventId,
      balances: this.db.prepare("SELECT token, balance, updatedEventId FROM balances WHERE account_id = ? ORDER BY token").all(id) };
  }

  accounts(after: string, limit: number) {
    return this.db.prepare(`SELECT account_id FROM accounts WHERE (length(account_id), account_id) > (length(?), ?)
      ORDER BY length(account_id), account_id LIMIT ?`).all(after, after, limit)
      .map(row => this.getAccount(String(row.account_id)));
  }

  events(after: string, limit: number, accountId?: string, inbound = false) {
    const rows = this.db.prepare(`SELECT e.* FROM events e
      WHERE e.id > ? AND (? IS NULL OR EXISTS (SELECT 1 FROM event_accounts a WHERE a.event_id = e.id AND a.account_id = ?))
      AND (? = 0 OR e.name = 'inbound_transfer') ORDER BY e.id LIMIT ?`)
      .all(after, accountId ?? null, accountId ?? null, inbound ? 1 : 0, limit);
    return rows.map(({ raw, decoded, ...row }) => ({ ...row, raw: JSON.parse(String(raw)), decoded: JSON.parse(String(decoded)) }));
  }
}
