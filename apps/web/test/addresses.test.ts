import { encodeContract, encodeAccount, toMuxedContract } from "@cap84-treasury/sdk";
import { describe, expect, it } from "vitest";
import {
  decodeAddress,
  describePreflight,
  encodeDepositAddress,
  generateDepositAddresses,
  parseRoutingId,
  preflight,
} from "../src/lib/addresses.js";
import { toCsv } from "../src/lib/csv.js";

const treasury = encodeContract(new Uint8Array(32).fill(7));
const other = encodeContract(new Uint8Array(32).fill(9));
const account = encodeAccount(new Uint8Array(32).fill(3));

describe("routing id parsing", () => {
  it("accepts u64 bounds and rejects everything else", () => {
    expect(parseRoutingId(" 18446744073709551615 ")).toBe(18446744073709551615n);
    for (const bad of ["", "-1", "1.5", "0x10", "18446744073709551616", "1e3", "123456789012345678901"]) {
      expect(() => parseRoutingId(bad), bad).toThrow(RangeError);
    }
  });
});

describe("W address encode/decode", () => {
  it("round-trips and agrees with the SDK encoder", () => {
    const w = encodeDepositAddress(treasury, "42");
    expect(w.startsWith("W")).toBe(true);
    expect(w).toBe(toMuxedContract(treasury, 42n));
    expect(decodeAddress(w)).toEqual({ ok: true, kind: "muxedContract", contract: treasury, id: 42n });
  });

  it("rejects the reserved zero id and non-contract bases", () => {
    expect(() => encodeDepositAddress(treasury, "0")).toThrow(/reserved/);
    expect(() => encodeDepositAddress(account, "1")).toThrow();
  });

  it("classifies plain addresses and reports garbage", () => {
    expect(decodeAddress(treasury)).toMatchObject({ ok: true, kind: "contract" });
    expect(decodeAddress(account)).toMatchObject({ ok: true, kind: "account" });
    expect(decodeAddress("W" + "A".repeat(10))).toMatchObject({ ok: false });
    const w = encodeDepositAddress(treasury, "5");
    const corrupted = w.slice(0, -1) + (w.endsWith("A") ? "B" : "A");
    expect(decodeAddress(corrupted).ok).toBe(false);
  });
});

describe("deposit address generation", () => {
  it("derives consecutive ids", () => {
    const rows = generateDepositAddresses({ contract: treasury, startId: "10", count: "3" });
    expect(rows.map((r) => r.id)).toEqual([10n, 11n, 12n]);
    expect(rows[2]?.muxedAddress).toBe(toMuxedContract(treasury, 12n));
  });

  it("validates count and start", () => {
    expect(() => generateDepositAddresses({ contract: treasury, startId: "1", count: "0" })).toThrow(/Count/);
    expect(() => generateDepositAddresses({ contract: treasury, startId: "1", count: "1001" })).toThrow(/Count/);
    expect(() => generateDepositAddresses({ contract: treasury, startId: "1", count: "x" })).toThrow(/Count/);
    expect(() => generateDepositAddresses({ contract: treasury, startId: "0", count: "1" })).toThrow(RangeError);
    expect(() => generateDepositAddresses({ contract: treasury, startId: "18446744073709551615", count: "2" })).toThrow();
  });
});

describe("destination preflight", () => {
  it("explains each rejection", () => {
    expect(describePreflight(preflight(treasury, treasury))).toMatch(/not a W/);
    expect(describePreflight(preflight(treasury, toMuxedContract(other, 1n)))).toMatch(/different treasury/);
    expect(describePreflight(preflight(treasury, "nonsense"))).not.toBe("");
    expect(describePreflight(preflight(treasury, toMuxedContract(treasury, 8n)))).toBe("Routes to sub-account 8");
  });
});

describe("csv export", () => {
  it("emits header and rows", () => {
    expect(toCsv([{ id: 1n, muxedAddress: "WABC" }])).toBe("id,address\n1,WABC");
  });
  it("defuses formulas and quotes separators", () => {
    expect(toCsv([{ id: 1n, muxedAddress: "=cmd" }])).toContain("'=cmd");
    expect(toCsv([{ id: 1n, muxedAddress: 'a,"b' }])).toContain('"a,""b"');
  });
});
