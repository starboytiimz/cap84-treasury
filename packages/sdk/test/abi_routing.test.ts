import assert from "node:assert/strict";
import { describe, it } from "node:test";

import {
  AccountStatusCode,
  assertValidAccountLabel,
  deriveSubAccountRange,
  describeTreasuryError,
  encodeAccount,
  encodeContract,
  encodeMuxedAccount,
  FIRST_ACCOUNT_ID,
  isSubAccountOf,
  MAX_LABEL_LEN,
  parseContractErrorCode,
  preflightDepositDestination,
  StrkeyError,
  toMuxedContract,
  TREASURY_EVENTS,
  TreasuryErrorCode,
  U64_MAX,
  validateAccountLabel,
} from "../src/index.js";

const TREASURY = "CAAQQDYWDUSCWMRZIBDU4VK4MNVHC6D7Q2GZJG5CVGYLPPWFZTJ5U2RQ";
const OTHER_CONTRACT = "CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAABSC4";

const bytes32 = (seed: number): Uint8Array =>
  Uint8Array.from({ length: 32 }, (_, i) => (i * 13 + seed) & 0xff);

describe("TreasuryErrorCode catalog & Soroban diagnostic parser", () => {
  it("maps contiguous codes 1..=41 with unique names and descriptions", () => {
    const entries = Object.entries(TreasuryErrorCode);
    assert.equal(entries.length, 41);
    const seenCodes = new Set<number>();
    for (const [name, code] of entries) {
      assert.equal(seenCodes.has(code), false, `duplicate code ${code}`);
      seenCodes.add(code);
      const info = describeTreasuryError(code);
      assert.ok(info !== undefined, `missing description for ${code}`);
      assert.equal(info.name, name);
      assert.equal(info.code, code);
      assert.ok(info.description.length > 15);
    }
    for (let code = 1; code <= entries.length; code++) {
      assert.ok(seenCodes.has(code), `missing code ${code}`);
    }
    assert.equal(describeTreasuryError(0), undefined);
    assert.equal(describeTreasuryError(999), undefined);
  });

  it("extracts typed contract error metadata from Soroban host error strings", () => {
    for (const [sample, expectedName, expectedCode] of [
      ["HostError: Error(Contract, #1)", "NotMuxed", 1],
      ["simulation failed: Error(Contract, #12) at ledger 51200", "AccountFrozen", 12],
      ["Error( Contract , #24 )", "TokenNotAllowed", 24],
      ["Error(Contract, #28)", "PayoutDestinationNotAllowed", 28],
      ["Error(Contract, #34)", "DuplicateAttributionRef", 34],
      ["Error(Contract, #36)", "TrackedTokenLimit", 36],
      ["Error(Contract, #37)", "InvalidSplitRule", 37],
      ["Error(Contract, #39)", "SweepLimitExceeded", 39],
      ["Error(Contract, #40)", "InvalidOutflowBudget", 40],
      ["Error(Contract, #41)", "OutflowBudgetExceeded", 41],
    ] as const) {
      const parsed = parseContractErrorCode(sample);
      assert.ok(parsed !== undefined, sample);
      assert.equal(parsed.name, expectedName);
      assert.equal(parsed.code, expectedCode);
    }

    for (const unparseable of [
      "HostError: Error(WasmVm, #1)",
      "HostError: Error(Auth, #1)",
      "Error(Contract, #0)",
      "Error(Contract, #42)",
      "network timeout",
    ]) {
      assert.equal(parseContractErrorCode(unparseable), undefined, unparseable);
    }
  });

  it("exposes AccountStatusCode discriminants and event topic limits within Soroban's 4-topic ceiling", () => {
    assert.deepEqual(AccountStatusCode, { Active: 0, Frozen: 1, Closed: 2 });
    for (const [key, spec] of Object.entries(TREASURY_EVENTS)) {
      assert.equal(key, spec.topic0);
      assert.ok(
        1 + spec.indexedTopics.length <= 4,
        `${key} exceeds Soroban 4-topic ContractEventV0 limit`,
      );
    }
  });
});

describe("validateAccountLabel", () => {
  it("accepts printable ASCII labels up to 64 bytes including interior spaces", () => {
    for (const ok of [
      "a",
      "merchant:acme-eu-01",
      "Desk A / Invoice 2026-42",
      "x".repeat(MAX_LABEL_LEN),
    ]) {
      assert.deepEqual(validateAccountLabel(ok), { valid: true }, ok);
      assert.doesNotThrow(() => assertValidAccountLabel(ok));
    }
  });

  it("rejects empty, space-padded, control-char, non-ASCII and >64-byte labels", () => {
    for (const bad of [
      "",
      " leading",
      "trailing ",
      "   ",
      "line\nbreak",
      "tab\there",
      "treasury-\u00e9",
      "emoji-\ud83d\udcb0",
      "x".repeat(MAX_LABEL_LEN + 1),
    ]) {
      const res = validateAccountLabel(bad);
      assert.equal(res.valid, false, `expected invalid: ${JSON.stringify(bad)}`);
      assert.throws(() => assertValidAccountLabel(bad), RangeError);
    }
  });
});

describe("preflightDepositDestination & sub-account derivation", () => {
  it("accepts valid W... addresses belonging to the target treasury with id >= 1", () => {
    for (const id of [FIRST_ACCOUNT_ID, 42n, U64_MAX]) {
      const w = toMuxedContract(TREASURY, id);
      const res = preflightDepositDestination(TREASURY, w);
      assert.deepEqual(res, {
        ok: true,
        treasuryContract: TREASURY,
        accountId: id,
        muxedAddress: w,
      });
      assert.equal(isSubAccountOf(TREASURY, w), true);
    }
  });

  it("maps plain G... and C... destinations to NotMuxed (#1)", () => {
    for (const plain of [TREASURY, OTHER_CONTRACT, encodeAccount(bytes32(4))]) {
      assert.deepEqual(preflightDepositDestination(TREASURY, plain), {
        ok: false,
        reason: "not_muxed",
        contractError: "NotMuxed",
        code: TreasuryErrorCode.NotMuxed,
      });
      assert.equal(isSubAccountOf(TREASURY, plain), false);
    }
  });

  it("maps M... accounts and foreign-contract W... addresses to WrongTreasury (#2)", () => {
    const gBase = encodeAccount(bytes32(7));
    const mAddr = encodeMuxedAccount(bytes32(7), 9n);
    assert.deepEqual(preflightDepositDestination(TREASURY, mAddr), {
      ok: false,
      reason: "wrong_treasury",
      contractError: "WrongTreasury",
      code: TreasuryErrorCode.WrongTreasury,
      actualBaseAddress: gBase,
    });

    const foreignW = toMuxedContract(OTHER_CONTRACT, 9n);
    assert.deepEqual(preflightDepositDestination(TREASURY, foreignW), {
      ok: false,
      reason: "wrong_treasury",
      contractError: "WrongTreasury",
      code: TreasuryErrorCode.WrongTreasury,
      actualBaseAddress: OTHER_CONTRACT,
    });
  });

  it("maps reserved routing id 0 to UnknownAccount (#3)", () => {
    const zeroW = toMuxedContract(TREASURY, 0n);
    assert.deepEqual(preflightDepositDestination(TREASURY, zeroW), {
      ok: false,
      reason: "reserved_zero_id",
      contractError: "UnknownAccount",
      code: TreasuryErrorCode.UnknownAccount,
    });
    assert.equal(isSubAccountOf(TREASURY, zeroW), false);
  });

  it("reports invalid_strkey on corrupted destination strings and throws on bad treasury", () => {
    const res = preflightDepositDestination(TREASURY, "WNOTVALIDSTRKEY");
    assert.equal(res.ok, false);
    if (!res.ok) {
      assert.equal(res.reason, "invalid_strkey");
    }
    assert.throws(
      () => preflightDepositDestination(encodeAccount(bytes32(1)), TREASURY),
      StrkeyError,
    );
  });

  it("derives contiguous sub-account ranges and guards u64 / count bounds", () => {
    assert.deepEqual(deriveSubAccountRange(TREASURY, 1, 0), []);
    const derived = deriveSubAccountRange(TREASURY, 10n, 3);
    assert.deepEqual(
      derived.map((d) => d.id),
      [10n, 11n, 12n],
    );
    for (const item of derived) {
      assert.equal(isSubAccountOf(TREASURY, item.muxedAddress), true);
    }

    assert.throws(() => deriveSubAccountRange(TREASURY, 0n, 1), RangeError);
    assert.throws(() => deriveSubAccountRange(TREASURY, 1n, -1), RangeError);
    assert.throws(() => deriveSubAccountRange(TREASURY, 1n, 1001), RangeError);
    assert.throws(() => deriveSubAccountRange(TREASURY, U64_MAX, 2), StrkeyError);
    assert.equal(deriveSubAccountRange( encodeContract(bytes32(2)), U64_MAX, 1).length, 1);
  });
});
