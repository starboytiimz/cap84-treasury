import { describe, expect, it } from "vitest";
import { formatAmount, IndexerClient, IndexerError, parseAmount } from "../src/lib/indexer.js";
import type { Fetcher } from "../src/lib/indexer.js";

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });

const account = (id: number) => ({ accountId: String(id), muxedAddress: `W${id}`, balances: [] });

describe("amount helpers", () => {
  it("formats with trimmed fractions", () => {
    expect(formatAmount("0")).toBe("0");
    expect(formatAmount("15000000")).toBe("1.5");
    expect(formatAmount("1")).toBe("0.0000001");
    expect(formatAmount("-12345678")).toBe("-1.2345678");
    expect(formatAmount("n/a")).toBe("n/a");
  });
  it("parses and rejects bad input", () => {
    expect(parseAmount("1.5")).toBe(15_000_000n);
    expect(parseAmount("0.0000001")).toBe(1n);
    for (const bad of ["0", "0.0", "-1", "1.00000001", "", "1,5", "abc"]) {
      expect(() => parseAmount(bad), bad).toThrow(RangeError);
    }
  });
  it("round-trips", () => {
    for (const v of ["1", "123456789", "100000000000000000000"]) expect(parseAmount(formatAmount(v))).toBe(BigInt(v));
  });
});

describe("IndexerClient", () => {
  it("requires an http(s) base URL", () => {
    expect(() => new IndexerClient("localhost:8080")).toThrow(IndexerError);
  });

  it("pages through accounts using the last id as cursor", async () => {
    const urls: string[] = [];
    const fetcher: Fetcher = async (url) => {
      urls.push(url);
      return url.includes("after=0&") ? json({ accounts: [account(1), account(2)] }) : json({ accounts: [account(3)] });
    };
    const all = await new IndexerClient("http://idx/", fetcher).allAccounts(2);
    expect(all.map((a) => a.accountId)).toEqual(["1", "2", "3"]);
    expect(urls).toEqual(["http://idx/v1/accounts?after=0&limit=2", "http://idx/v1/accounts?after=2&limit=2"]);
  });

  it("surfaces API error bodies with status", async () => {
    const client = new IndexerClient("http://idx", async () => json({ error: "Account unavailable in indexed history" }, 404));
    await expect(client.account("9")).rejects.toMatchObject({ status: 404, message: "Account unavailable in indexed history" });
  });

  it("wraps network failures", async () => {
    const client = new IndexerClient("http://idx", async () => {
      throw new TypeError("fetch failed");
    });
    await expect(client.health()).rejects.toThrow(/unreachable: fetch failed/);
  });

  it("encodes the account id in event queries", async () => {
    let seen = "";
    const client = new IndexerClient("http://idx", async (url) => ((seen = url), json({ events: [] })));
    expect(await client.accountEvents("12", 5)).toEqual([]);
    expect(seen).toBe("http://idx/v1/accounts/12/events?limit=5");
  });
});
