import Fastify from "fastify";
import { U64_MAX } from "@cap84-treasury/sdk";
import type { EventStore } from "./store.js";

function accountId(value: string): boolean {
  return /^[1-9]\d{0,19}$/.test(value) && BigInt(value) <= U64_MAX;
}

interface PageQuery { after?: string; limit?: string }

function pagination(query: PageQuery, accounts: boolean) {
  const limit = query.limit === undefined ? 100 : Number(query.limit);
  const after = query.after ?? (accounts ? "0" : "");
  if (typeof after !== "string" || (accounts ? after !== "0" && !accountId(after) : after !== "" && !/^\d{19}-\d{10}$/.test(after))
    || (query.limit !== undefined && (typeof query.limit !== "string" || !/^\d+$/.test(query.limit)))
    || !Number.isInteger(limit) || limit < 1 || limit > 200) return undefined;
  return { after, limit };
}

export function buildApi(store: EventStore, pollError: () => string | null = () => null) {
  const app = Fastify();
  app.get("/health", async () => ({ scope: store.scope, checkpoint: store.checkpoint(), lastPollError: pollError() }));
  app.get<{ Querystring: PageQuery }>("/v1/accounts", async (request, reply) => {
    const page = pagination(request.query, true);
    if (!page) return reply.code(400).send({ error: "Invalid pagination" });
    return { accounts: store.accounts(page.after, page.limit) };
  });
  app.get<{ Params: { id: string } }>("/v1/accounts/:id", async (request, reply) => {
    if (!accountId(request.params.id)) return reply.code(400).send({ error: "Invalid account ID" });
    const account = store.getAccount(request.params.id);
    if (!account) return reply.code(404).send({ error: "Account unavailable in indexed history" });
    return account;
  });
  app.get<{ Params: { id: string }; Querystring: PageQuery }>("/v1/accounts/:id/events", async (request, reply) => {
    const page = pagination(request.query, false);
    if (!page || !accountId(request.params.id)) return reply.code(400).send({ error: "Invalid account ID or pagination" });
    return { events: store.events(page.after, page.limit, request.params.id) };
  });
  for (const path of ["/v1/events", "/v1/inbound"]) {
    app.get<{ Querystring: PageQuery }>(path, async (request, reply) => {
      const page = pagination(request.query, false);
      if (!page) return reply.code(400).send({ error: "Invalid pagination" });
      return { events: store.events(page.after, page.limit, undefined, path === "/v1/inbound") };
    });
  }
  return app;
}
