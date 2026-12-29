import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { encodeAccount, encodeContract, encodeScValBase64, scAddress, scBool, scI128, scSymbol, scSymbolMap, scU64, toMuxedContract, U64_MAX } from "@cap84-treasury/sdk";
import type { ScValNode } from "@cap84-treasury/sdk";
import { buildApi } from "../src/api.js";
import { SorobanRpc } from "../src/rpc.js";
import type { EventPage, LedgerEvent } from "../src/rpc.js";
import { EventStore } from "../src/store.js";

const treasury = encodeContract(new Uint8Array(32).fill(1));
const token = encodeContract(new Uint8Array(32).fill(2));
const owner = encodeAccount(new Uint8Array(32).fill(3));
const scope = { treasury, tokens: [token], networkPassphrase: "Test SDF Network ; September 2015", startLedger: 100 };
const amount = 2n ** 80n;
const account = U64_MAX;

function event(index: number, contractId: string, topics: ScValNode[], data: ScValNode): LedgerEvent {
  return { id: `${((100n << 32n) + 4096n).toString().padStart(19, "0")}-${String(index).padStart(10, "0")}`,
    ledger: 100, ledgerClosedAt: "2026-12-28T12:00:00Z", txHash: "ab".repeat(32),
    contractId, type: "contract", topic: topics.map(encodeScValBase64), value: encodeScValBase64(data) };
}

const opening = (index: number, id: bigint) => event(index, treasury, [scSymbol("account_opened"), scU64(id)], scSymbolMap({ owner: scAddress(owner) }));
const transfer = (index: number, destination: string) => event(index, token, [scSymbol("transfer"), scAddress(owner), scAddress(destination)], scI128(amount));
const credit = event(4, treasury, [scSymbol("deposited"), scU64(account), scAddress(token)], scSymbolMap({ from: scAddress(owner), amount: scI128(amount), balance: scI128(amount) }));
const split = event(6, treasury, [scSymbol("internal_transferred"), scU64(account), scU64(2n), scAddress(token)], scSymbolMap({ caller: scAddress(owner), amount: scI128(5n), from_balance: scI128(amount - 5n), to_balance: scI128(5n) }));
const page = (cursor: string, events: LedgerEvent[]): EventPage => ({ cursor, events, latestLedger: 105, oldestLedger: 90 });

test("HTTP RPC ingestion, split projection, exact values, durable cursor and replay", async t => {
  const temp = mkdtempSync(join(tmpdir(), "cap84-indexer-"));
  const path = join(temp, "test.sqlite");
  t.after(() => rmSync(temp, { recursive: true, force: true }));
  const direct = transfer(3, toMuxedContract(treasury, account));
  const observed = transfer(7, toMuxedContract(treasury, 8n));
  const unrelated = transfer(8, owner);
  const pages = new Map<string | null, EventPage>([
    [null, page("first", [opening(1, account), opening(2, 2n), direct])],
    ["first", page("second", [direct, credit, event(5, treasury, [scSymbol("split_rule_updated"), scU64(account)], scSymbolMap({ enabled: scBool(true) })), split, observed, unrelated])],
    ["second", page("third", [split, observed, unrelated])],
    ["third", page("empty", [])],
  ]);
  const requests: Record<string, unknown>[] = [];
  const server = createServer(async (request, response) => {
    try {
      let body = "";
      for await (const chunk of request) body += chunk;
      const rpc = JSON.parse(body);
      requests.push(rpc);
      const result = rpc.method === "getNetwork" ? { passphrase: scope.networkPassphrase } : pages.get(rpc.params.pagination.cursor ?? null);
      response.setHeader("content-type", "application/json");
      response.end(JSON.stringify({ jsonrpc: "2.0", id: rpc.id, ...(result ? { result } : { error: { code: -32602, message: "expired cursor" } }) }));
    } catch (error) {
      response.statusCode = 500;
      response.end(String(error));
    }
  });
  await new Promise<void>(resolve => server.listen(0, "127.0.0.1", resolve));
  t.after(() => new Promise<void>(resolve => server.close(() => resolve())));
  const address = server.address();
  assert(address && typeof address !== "string");
  const rpc = new SorobanRpc(`http://127.0.0.1:${address.port}`, scope);
  await rpc.verifyNetwork();
  await assert.rejects(new SorobanRpc(rpc.url, { ...scope, networkPassphrase: "wrong network" }).verifyNetwork(), /passphrase mismatch/);
  let store = new EventStore(path, scope);
  try {
    store.applyPage(null, await rpc.getEvents(null));
    assert.equal(store.getAccount(account.toString()).balances.length, 0);
    assert.equal(store.checkpoint().cursor, "first");
  } finally { store.close(); }
  assert.throws(() => new EventStore(path, { ...scope, startLedger: 101 }), /scope mismatch/);
  store = new EventStore(path, scope);
  t.after(() => store.close());
  const app = buildApi(store);
  t.after(() => app.close());
  for (const cursor of ["first", "second", "third"]) {
    assert.equal(store.checkpoint().cursor, cursor);
    store.applyPage(cursor, await rpc.getEvents(cursor));
  }
  assert.deepEqual(requests[2]?.params, { startLedger: 100, filters: [
    { type: "contract", contractIds: [treasury] },
    { type: "contract", contractIds: [token], topics: [[encodeScValBase64(scSymbol("transfer")), "**"]] },
  ], xdrFormat: "base64", pagination: { limit: 1000 } });
  assert.equal((requests[3]?.params as { startLedger?: number }).startLedger, undefined);
  const result = (await app.inject(`/v1/accounts/${account}`)).json();
  assert.equal(result.accountId, account.toString());
  assert.equal(result.muxedAddress, toMuxedContract(treasury, account));
  assert.equal(result.splitEnabled, true);
  assert.equal(result.balances[0].balance, (amount - 5n).toString());
  assert.equal((await app.inject("/v1/accounts/2")).json().balances[0].balance, "5");
  assert.equal((await app.inject("/v1/accounts?limit=1")).json().accounts[0].accountId, "2");
  assert.equal((await app.inject("/v1/accounts?after=2")).json().accounts[0].accountId, account.toString());
  assert.equal((await app.inject("/v1/events")).json().events.length, 7);
  assert.equal((await app.inject(`/v1/events?after=${credit.id}&limit=1`)).json().events[0].name, "split_rule_updated");
  assert.equal((await app.inject("/v1/accounts/2/events")).json().events.length, 2);
  const inbound = (await app.inject("/v1/inbound")).json().events;
  assert.equal(inbound.length, 2);
  assert.equal(inbound[0].decoded.amount, amount.toString());
  assert.equal(inbound[1].decoded.classification, "muxed_subaccount_transfer");
  assert.equal((await app.inject("/v1/accounts/8")).statusCode, 404);
  assert.equal((await app.inject("/v1/accounts/8/events")).json().events.length, 1);
  for (const url of ["/v1/accounts/0", "/v1/accounts/18446744073709551616", "/v1/events?limit=0", "/v1/events?after=invalid", "/v1/accounts?limit=1&limit=2"]) {
    assert.equal((await app.inject(url)).statusCode, 400);
  }
  assert.equal((await app.inject("/health")).json().checkpoint.cursor, "empty");
  await assert.rejects(rpc.getEvents("empty"), /expired cursor/);
  assert.equal(store.checkpoint().cursor, "empty");
});

test("malformed page and stale concurrent response cannot advance or partially commit", () => {
  const store = new EventStore(":memory:", scope);
  try {
    const opened = opening(1, account);
    const malformed = { ...credit, value: "invalid" };
    assert.throws(() => store.applyPage(null, page("bad", [opened, malformed])));
    assert.equal(store.checkpoint().cursor, null);
    assert.equal(store.events("", 10).length, 0);
    assert.equal(store.getAccount(account.toString()), undefined);
    store.applyPage(null, page("good", [opened, credit]));
    assert.throws(() => store.applyPage(null, page("stale", [])), /Checkpoint changed/);
    assert.throws(() => store.applyPage("good", page("bad", [{ ...credit, value: opened.value }])), /Conflicting event/);
    assert.throws(() => store.applyPage("good", page("bad", [split, credit])), /out of order/);
    assert.throws(() => store.applyPage("good", page("good", [split])), /cursor did not advance/);
    assert.equal(store.checkpoint().cursor, "good");
    assert.equal(store.getAccount(account.toString()).balances[0].balance, amount.toString());
    store.applyPage("good", page("retry", [credit, split]));
    assert.equal(store.getAccount(account.toString()).balances[0].balance, (amount - 5n).toString());
  } finally { store.close(); }
});


test("direct transfer observations preserve muxed map IDs without creating account balances", () => {
  const store = new EventStore(":memory:", scope);
  try {
    const mapped = event(1, token, [scSymbol("transfer"), scAddress(owner), scAddress(treasury)],
      scSymbolMap({ amount: scI128(amount), to_muxed_id: scU64(account) }));
    const reserved = transfer(2, toMuxedContract(treasury, 0n));
    const unmuxed = transfer(3, treasury);
    store.applyPage(null, page("observations", [mapped, reserved, unmuxed]));
    assert.deepEqual(store.events("", 10, undefined, true).map(row => row.decoded.classification), [
      "muxed_subaccount_transfer", "reserved_zero_id", "unmuxed_treasury_transfer",
    ]);
    assert.equal(store.events("", 10, account.toString()).length, 1);
    assert.equal(store.accounts("0", 10).length, 0);
    const attribution = event(4, treasury, [scSymbol("attributed"), scU64(account), scAddress(token)],
      scSymbolMap({ amount: scI128(amount), balance: scI128(amount) }));
    store.applyPage("observations", page("credit", [attribution]));
    const indexed = store.getAccount(account.toString());
    assert.equal(indexed.owner, undefined);
    assert.equal(indexed.status, undefined);
    assert.equal(indexed.balances[0].balance, amount.toString());
  } finally { store.close(); }
});
