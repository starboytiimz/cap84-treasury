import { setTimeout as delay } from "node:timers/promises";
import { buildApi } from "./api.js";
import { SorobanRpc } from "./rpc.js";
import { EventStore } from "./store.js";

function required(name: string): string {
  const value = process.env[name];
  if (!value) throw new Error(`${name} is required`);
  return value;
}

const rpc = new SorobanRpc(required("RPC_URL"), {
  treasury: required("TREASURY_CONTRACT"), networkPassphrase: required("NETWORK_PASSPHRASE"),
  tokens: (process.env.TOKEN_CONTRACTS ?? "").split(",").map(token => token.trim()).filter(Boolean),
  startLedger: Number(required("START_LEDGER")),
}, Number(process.env.PAGE_LIMIT ?? 1000));
const interval = Number(process.env.POLL_INTERVAL_MS ?? 5000);
if (!Number.isInteger(interval) || interval < 100 || interval > 2_147_483_647) throw new Error("Invalid poll interval");
await rpc.verifyNetwork();
const store = new EventStore(process.env.DB_PATH ?? "treasury.sqlite", rpc.scope);
let lastError: string | null = null;
const app = buildApi(store, () => lastError);
const stop = new AbortController();
for (const signal of ["SIGINT", "SIGTERM"] as const) process.once(signal, () => stop.abort());
try {
  await app.listen({ port: Number(process.env.PORT ?? 3001), host: process.env.HOST ?? "127.0.0.1" });
  while (!stop.signal.aborted) {
    try {
      const cursor = store.checkpoint().cursor;
      const page = await rpc.getEvents(cursor);
      store.applyPage(cursor, page);
      lastError = null;
      if (page.events.length === rpc.limit && page.cursor !== cursor) continue;
    } catch (error) {
      lastError = error instanceof Error ? error.message : String(error);
      console.error(lastError);
    }
    await delay(interval, undefined, { signal: stop.signal }).catch(error => {
      if (!stop.signal.aborted) throw error;
    });
  }
} finally {
  await app.close();
  store.close();
}
