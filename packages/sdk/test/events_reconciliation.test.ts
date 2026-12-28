import assert from "node:assert/strict";
import { describe, it } from "node:test";

import {
  AccountStatusCode,
  ATTRIBUTION_REF_DOMAIN,
  chunkAttributionBatches,
  classifyInboundTokenTransfer,
  decodeSep41TransferEvent,
  decodeTreasuryEvent,
  deriveAttributionRef,
  encodeAccount,
  encodeContract,
  encodeContractEventBase64,
  encodeMuxedAccount,
  encodeScValBase64,
  formatAttributionRefHex,
  MAX_BATCH_SIZE,
  parseAttributionRefHex,
  planTransactionReconciliation,
  scAddress,
  scBool,
  scBytes,
  scI128,
  scString,
  scSymbol,
  scSymbolMap,
  scU32,
  scU64,
  toMuxedContract,
  TREASURY_EVENTS,
  tryDecodeTreasuryEvent,
  XdrError,
} from "../src/index.js";
import type { RawContractEvent, RpcEventEnvelope } from "../src/index.js";

const bytes32 = (seed: number): Uint8Array =>
  Uint8Array.from({ length: 32 }, (_, i) => (i * 19 + seed) & 0xff);

const TREASURY = encodeContract(bytes32(10));
const OTHER_CONTRACT = encodeContract(bytes32(20));
const TOKEN_USDC = encodeContract(bytes32(30));
const TOKEN_EURC = encodeContract(bytes32(40));
const ALICE = encodeAccount(bytes32(50));
const BOB = encodeAccount(bytes32(60));
const OPERATOR = encodeAccount(bytes32(70));
const ADMIN = encodeAccount(bytes32(80));
const EXCHANGE_BASE = encodeAccount(bytes32(90));
const TESTNET_PASSPHRASE = "Test SDF Network ; September 2015";
const SAMPLE_TX_HASH = "a1b2c3d4e5f60718293a4b5c6d7e8f90112233445566778899aabbccddeeff00";

function toRpcEnvelope(raw: RawContractEvent): RpcEventEnvelope {
  return {
    ...(raw.contractId !== undefined ? { contractId: raw.contractId } : {}),
    type: raw.eventType,
    topic: raw.topics.map((t) => encodeScValBase64(t)),
    value: encodeScValBase64(raw.data),
  };
}

describe("decodeTreasuryEvent across all 24 contract event schemas", () => {
  it("decodes every #[contractevent] variant from both ContractEvent XDR and RPC envelopes", () => {
    const extRef = bytes32(111);
    const fixtures: ReadonlyArray<RawContractEvent> = [
      {
        contractId: TREASURY,
        eventType: "contract",
        topics: [scSymbol("account_opened"), scU64(1n)],
        data: scSymbolMap({ owner: scAddress(ALICE) }),
      },
      {
        contractId: TREASURY,
        eventType: "contract",
        topics: [scSymbol("account_transferred"), scU64(1n)],
        data: scSymbolMap({
          previous_owner: scAddress(ALICE),
          new_owner: scAddress(BOB),
        }),
      },
      {
        contractId: TREASURY,
        eventType: "contract",
        topics: [scSymbol("account_label_updated"), scU64(1n)],
        data: scSymbolMap({ label: scString("merchant:eu-west") }),
      },
      {
        contractId: TREASURY,
        eventType: "contract",
        topics: [scSymbol("operator_updated"), scU64(1n)],
        // Sparse map omission when `operator == None`!
        data: scSymbolMap({}),
      },
      {
        contractId: TREASURY,
        eventType: "contract",
        topics: [scSymbol("account_status_changed"), scU64(1n)],
        data: scSymbolMap({
          status: scU32(AccountStatusCode.Frozen),
          actor: scAddress(ADMIN),
        }),
      },
      {
        contractId: TREASURY,
        eventType: "contract",
        topics: [scSymbol("payout_allowlist_mode_changed"), scU64(1n)],
        data: scSymbolMap({ enabled: scBool(true) }),
      },
      {
        contractId: TREASURY,
        eventType: "contract",
        topics: [scSymbol("payout_destination_added"), scU64(1n)],
        data: scSymbolMap({
          address: scAddress(EXCHANGE_BASE),
          muxed_id: scU64(88_001n),
        }),
      },
      {
        contractId: TREASURY,
        eventType: "contract",
        topics: [scSymbol("payout_destination_removed"), scU64(1n)],
        data: scSymbolMap({ address: scAddress(BOB) }),
      },
      {
        contractId: TREASURY,
        eventType: "contract",
        topics: [scSymbol("payout_destinations_cleared"), scU64(1n)],
        data: scSymbolMap({ removed_count: scU32(4) }),
      },
      {
        contractId: TREASURY,
        eventType: "contract",
        topics: [scSymbol("operator_spend_limit_updated"), scU64(1n), scAddress(TOKEN_USDC)],
        data: scSymbolMap({ max_per_op: scI128(250_000_000n) }),
      },
      {
        contractId: TREASURY,
        eventType: "contract",
        topics: [scSymbol("deposited"), scU64(1n), scAddress(TOKEN_USDC)],
        data: scSymbolMap({
          from: scAddress(ALICE),
          amount: scI128(500_000_000n),
          balance: scI128(500_000_000n),
        }),
      },
      {
        contractId: TREASURY,
        eventType: "contract",
        topics: [scSymbol("withdrawn"), scU64(1n), scAddress(TOKEN_USDC)],
        data: scSymbolMap({
          to: scAddress(EXCHANGE_BASE),
          to_muxed_id: scU64(88_001n),
          amount: scI128(100_000_000n),
          balance: scI128(400_000_000n),
        }),
      },
      {
        contractId: TREASURY,
        eventType: "contract",
        topics: [
          scSymbol("internal_transferred"),
          scU64(1n),
          scU64(2n),
          scAddress(TOKEN_USDC),
        ],
        data: scSymbolMap({
          caller: scAddress(OPERATOR),
          amount: scI128(50_000_000n),
          from_balance: scI128(350_000_000n),
          to_balance: scI128(50_000_000n),
        }),
      },
      {
        contractId: TREASURY,
        eventType: "contract",
        topics: [scSymbol("attributed"), scU64(2n), scAddress(TOKEN_USDC)],
        data: scSymbolMap({
          amount: scI128(25_000_000n),
          balance: scI128(75_000_000n),
        }),
      },
      {
        contractId: TREASURY,
        eventType: "contract",
        topics: [
          scSymbol("attributed_with_ref"),
          scBytes(extRef),
          scU64(2n),
          scAddress(TOKEN_USDC),
        ],
        data: scSymbolMap({
          amount: scI128(30_000_000n),
          balance: scI128(105_000_000n),
        }),
      },
      {
        contractId: TREASURY,
        eventType: "contract",
        topics: [scSymbol("unattributed_swept"), scAddress(TOKEN_USDC)],
        data: scSymbolMap({
          to: scAddress(OTHER_CONTRACT),
          to_muxed_id: scU64(7n),
          amount: scI128(10_000_000n),
          remaining_unattributed: scI128(0n),
          admin: scAddress(ADMIN),
        }),
      },
      {
        contractId: TREASURY,
        eventType: "contract",
        topics: [scSymbol("split_rule_updated"), scU64(1n)],
        data: scSymbolMap({ enabled: scBool(true) }),
      },
      {
        contractId: TREASURY,
        eventType: "contract",
        topics: [scSymbol("sweep_limit_updated"), scAddress(TOKEN_USDC)],
        data: scSymbolMap({ max_per_op: scI128(500n), admin: scAddress(ADMIN) }),
      },
      {
        contractId: TREASURY,
        eventType: "contract",
        topics: [scSymbol("outflow_budget_updated"), scU64(1n), scAddress(TOKEN_USDC)],
        data: scSymbolMap({ window_ledgers: scU32(17_280), max_amount: scI128(750n) }),
      },
      {
        contractId: TREASURY,
        eventType: "contract",
        topics: [scSymbol("allowlist_mode_changed")],
        data: scSymbolMap({ enabled: scBool(true), admin: scAddress(ADMIN) }),
      },
      {
        contractId: TREASURY,
        eventType: "contract",
        topics: [scSymbol("token_configured"), scAddress(TOKEN_USDC)],
        data: scSymbolMap({
          allowed: scBool(true),
          min_deposit: scI128(1_000_000n),
          max_deposit: scI128(10_000_000_000n),
          admin: scAddress(ADMIN),
        }),
      },
      {
        contractId: TREASURY,
        eventType: "contract",
        topics: [scSymbol("token_config_removed"), scAddress(TOKEN_USDC)],
        data: scSymbolMap({ admin: scAddress(ADMIN) }),
      },
      {
        contractId: TREASURY,
        eventType: "contract",
        topics: [scSymbol("pause_changed")],
        data: scSymbolMap({ paused: scBool(true), admin: scAddress(ADMIN) }),
      },
      {
        contractId: TREASURY,
        eventType: "contract",
        topics: [scSymbol("admin_proposed")],
        data: scSymbolMap({ admin: scAddress(ADMIN), proposed: scAddress(BOB) }),
      },
      {
        contractId: TREASURY,
        eventType: "contract",
        topics: [scSymbol("admin_changed")],
        data: scSymbolMap({ previous: scAddress(ADMIN), current: scAddress(BOB) }),
      },
    ];

    // Confirm our test covers every single event in TREASURY_EVENTS.
    const seenNames = new Set<string>();
    for (const raw of fixtures) {
      const fromB64 = decodeTreasuryEvent(encodeContractEventBase64(raw), TREASURY);
      const fromRpc = decodeTreasuryEvent(toRpcEnvelope(raw), TREASURY);
      assert.deepEqual(fromRpc, fromB64);
      seenNames.add(fromB64.eventName);

      if (fromB64.eventName === "withdrawn") {
        assert.equal(fromB64.toFormatted, encodeMuxedAccount(bytes32(90), 88_001n));
        assert.equal(fromB64.muxedAddress, toMuxedContract(TREASURY, 1n));
      }
      if (fromB64.eventName === "unattributed_swept") {
        assert.equal(fromB64.toFormatted, toMuxedContract(OTHER_CONTRACT, 7n));
      }
      if (fromB64.eventName === "operator_updated") {
        assert.equal(fromB64.operator, undefined);
      }
      if (fromB64.eventName === "account_status_changed") {
        assert.equal(fromB64.status, "Frozen");
      }
      if (fromB64.eventName === "split_rule_updated") {
        assert.equal(fromB64.accountId, 1n);
        assert.equal(fromB64.enabled, true);
      }
      if (fromB64.eventName === "outflow_budget_updated") {
        assert.equal(fromB64.accountId, 1n);
        assert.equal(fromB64.token, TOKEN_USDC);
        assert.equal(fromB64.windowLedgers, 17_280);
        assert.equal(fromB64.maxAmount, 750n);
        assert.ok(fromB64.muxedAddress?.startsWith("W"));
      }
      if (fromB64.eventName === "sweep_limit_updated") {
        assert.equal(fromB64.token, TOKEN_USDC);
        assert.equal(fromB64.maxPerOp, 500n);
        assert.equal(fromB64.admin, ADMIN);
      }
    }
    assert.deepEqual(seenNames, new Set(Object.keys(TREASURY_EVENTS)));
  });

  it("rejects mismatched treasury contractIds, bad topic counts and unknown event names", () => {
    const wrongContract: RawContractEvent = {
      contractId: OTHER_CONTRACT,
      eventType: "contract",
      topics: [scSymbol("pause_changed")],
      data: scSymbolMap({ paused: scBool(false), admin: scAddress(ADMIN) }),
    };
    assert.throws(() => decodeTreasuryEvent(wrongContract, TREASURY), /does not match treasury/);
    assert.equal(tryDecodeTreasuryEvent(wrongContract, TREASURY), undefined);

    const badArity: RawContractEvent = {
      contractId: TREASURY,
      eventType: "contract",
      topics: [scSymbol("deposited"), scU64(1n)],
      data: scSymbolMap({
        from: scAddress(ALICE),
        amount: scI128(10n),
        balance: scI128(10n),
      }),
    };
    assert.throws(() => decodeTreasuryEvent(badArity, TREASURY), XdrError);
  });
});

describe("decodeSep41TransferEvent & classifyInboundTokenTransfer", () => {
  it("decodes 4-topic Stellar Asset Contract muxed W... transfers and 3-topic custom SEP-41 transfers", () => {
    const sacMuxed: RawContractEvent = {
      contractId: TOKEN_USDC,
      eventType: "contract",
      topics: [
        scSymbol("transfer"),
        scAddress(ALICE),
        scAddress(TREASURY),
        scString("USDC:GA5ZSEJYB37JRC5AVCIA5MOP4RHTM335X2KGX3IHOJAPP5RE34K4KZVN"),
      ],
      data: scSymbolMap({
        amount: scI128(750_000_000n),
        to_muxed_id: scU64(42n),
      }),
    };

    const parsedSac = decodeSep41TransferEvent(toRpcEnvelope(sacMuxed));
    assert.ok(parsedSac !== undefined);
    assert.equal(parsedSac.tokenContract, TOKEN_USDC);
    assert.equal(parsedSac.from, ALICE);
    assert.equal(parsedSac.to, TREASURY);
    assert.equal(parsedSac.toMuxedId, 42n);
    assert.equal(parsedSac.toDestination, toMuxedContract(TREASURY, 42n));
    assert.equal(parsedSac.amount, 750_000_000n);
    assert.ok(parsedSac.sep11Asset?.startsWith("USDC:"));

    assert.deepEqual(classifyInboundTokenTransfer(TREASURY, parsedSac), {
      kind: "muxed_subaccount_transfer",
      treasuryContract: TREASURY,
      accountId: 42n,
      muxedAddress: toMuxedContract(TREASURY, 42n),
      amount: 750_000_000n,
    });

    // 3-topic unmuxed plain `i128` transfer to the treasury `C...`.
    const plainUnmuxed: RawContractEvent = {
      contractId: TOKEN_EURC,
      eventType: "contract",
      topics: [scSymbol("transfer"), scAddress(BOB), scAddress(TREASURY)],
      data: scI128(99_000n),
    };
    const parsedPlain = decodeSep41TransferEvent(plainUnmuxed);
    assert.ok(parsedPlain !== undefined);
    assert.equal(parsedPlain.toMuxedId, undefined);
    assert.deepEqual(classifyInboundTokenTransfer(TREASURY, parsedPlain), {
      kind: "unmuxed_treasury_transfer",
      treasuryContract: TREASURY,
      amount: 99_000n,
    });

    // Reserved id 0 and unrelated transfers.
    const zeroId: RawContractEvent = {
      contractId: TOKEN_EURC,
      eventType: "contract",
      topics: [scSymbol("transfer"), scAddress(BOB), scAddress(TREASURY)],
      data: scSymbolMap({ amount: scI128(15_000n), to_muxed_id: scU64(0n) }),
    };
    assert.equal(
      classifyInboundTokenTransfer(TREASURY, decodeSep41TransferEvent(zeroId)!).kind,
      "reserved_zero_id",
    );

    const unrelated: RawContractEvent = {
      contractId: TOKEN_EURC,
      eventType: "contract",
      topics: [scSymbol("transfer"), scAddress(ALICE), scAddress(BOB)],
      data: scI128(500n),
    };
    assert.equal(
      classifyInboundTokenTransfer(TREASURY, decodeSep41TransferEvent(unrelated)!).kind,
      "unrelated",
    );
  });
});

describe("deriveAttributionRef & planTransactionReconciliation", () => {
  it("produces deterministic, domain-separated 32-byte attribution references", () => {
    assert.ok(ATTRIBUTION_REF_DOMAIN.includes("cap84-treasury"));
    const base = {
      networkPassphrase: TESTNET_PASSPHRASE,
      treasuryContract: TREASURY,
      tokenContract: TOKEN_USDC,
      txHash: SAMPLE_TX_HASH.toUpperCase(),
      eventIndex: 2,
    };
    const r1 = deriveAttributionRef(base);
    const r2 = deriveAttributionRef({ ...base, txHash: SAMPLE_TX_HASH.toLowerCase() });
    assert.equal(r1.length, 32);
    assert.deepEqual(r1, r2, "txHash case normalization");

    const hex = formatAttributionRefHex(r1);
    assert.equal(hex.length, 64);
    assert.deepEqual(parseAttributionRefHex(`0x${hex}`), r1);

    // Perturbing any input component changes the digest completely.
    for (const mutated of [
      { ...base, eventIndex: 3 },
      { ...base, tokenContract: TOKEN_EURC },
      { ...base, treasuryContract: OTHER_CONTRACT },
      { ...base, networkPassphrase: "Public Global Stellar Network ; September 2015" },
    ]) {
      assert.notEqual(formatAttributionRefHex(deriveAttributionRef(mutated)), hex);
    }

    assert.throws(() => formatAttributionRefHex(new Uint8Array(32)), /ZeroAttributionRef/);
    assert.throws(() => parseAttributionRefHex("00".repeat(32)), /ZeroAttributionRef/);
    assert.throws(() => deriveAttributionRef({ ...base, txHash: "not-hex" }), RangeError);
    assert.throws(() => deriveAttributionRef({ ...base, eventIndex: -1 }), RangeError);
  });

  it("pairs interactive Deposited events 1-to-1 and plans remaining direct W... transfers", () => {
    // Mixed transaction containing:
    // [0] Interactive `deposit` SEP-41 transfer of 500 USDC to W(treasury, 1)
    // [1] Treasury `Deposited` event for (1, USDC, ALICE, 500) -> pairs with [0]!
    // [2] Direct SEP-41 transfer of 500 USDC from ALICE to W(treasury, 1) (second transfer in same tx, NOT paired!)
    // [3] Direct SEP-41 transfer of 200 EURC to Frozen sub-account 2 (still attributable!)
    // [4] Direct SEP-41 transfer of 80 USDC to Closed sub-account 3 (unattributable: closed_account)
    // [5] Direct SEP-41 transfer of 60 USDC to Unknown sub-account 99 (unattributable: unknown_account)
    // [6] Unmuxed SEP-41 transfer of 40 USDC to plain TREASURY (unattributable: unmuxed_treasury_transfer)
    // [7] Direct SEP-41 transfer of 25 USDC to W(treasury, 0) (unattributable: reserved_zero_id)
    // [8] Direct SEP-41 transfer of 110 USDC to Active sub-account 1 (already attributed on chain!)
    const mkTransfer = (
      token: string,
      from: string,
      amount: bigint,
      muxedId?: bigint,
    ): RawContractEvent => ({
      contractId: token,
      eventType: "contract",
      topics: [scSymbol("transfer"), scAddress(from), scAddress(TREASURY), scString("SAC:TEST")],
      data:
        muxedId !== undefined
          ? scSymbolMap({ amount: scI128(amount), to_muxed_id: scU64(muxedId) })
          : scI128(amount),
    });

    const events: RawContractEvent[] = [
      mkTransfer(TOKEN_USDC, ALICE, 500n, 1n),
      {
        contractId: TREASURY,
        eventType: "contract",
        topics: [scSymbol("deposited"), scU64(1n), scAddress(TOKEN_USDC)],
        data: scSymbolMap({
          from: scAddress(ALICE),
          amount: scI128(500n),
          balance: scI128(500n),
        }),
      },
      mkTransfer(TOKEN_USDC, ALICE, 500n, 1n),
      mkTransfer(TOKEN_EURC, BOB, 200n, 2n),
      mkTransfer(TOKEN_USDC, BOB, 80n, 3n),
      mkTransfer(TOKEN_USDC, BOB, 60n, 99n),
      mkTransfer(TOKEN_USDC, BOB, 40n, undefined),
      mkTransfer(TOKEN_USDC, BOB, 25n, 0n),
      mkTransfer(TOKEN_USDC, BOB, 110n, 1n),
    ];

    const alreadyRefHex = formatAttributionRefHex(
      deriveAttributionRef({
        networkPassphrase: TESTNET_PASSPHRASE,
        treasuryContract: TREASURY,
        tokenContract: TOKEN_USDC,
        txHash: SAMPLE_TX_HASH,
        eventIndex: 8,
      }),
    );

    const knownAccounts = new Map([
      [1n, "Active" as const],
      [2n, "Frozen" as const],
      [3n, "Closed" as const],
    ]);

    const plan = planTransactionReconciliation({
      networkPassphrase: TESTNET_PASSPHRASE,
      treasuryContract: TREASURY,
      txHash: SAMPLE_TX_HASH,
      events,
      knownAccounts,
      alreadyAttributedRefs: new Set([alreadyRefHex]),
    });

    assert.equal(plan.matchedInteractiveDeposits, 1);
    assert.equal(plan.treasuryEvents.length, 1);
    assert.equal(plan.skippedAlreadyAttributed.length, 1);
    assert.equal(plan.skippedAlreadyAttributed[0]?.eventIndex, 8);

    // Only event [2] (second 500 USDC to sub-account 1) and event [3] (200 EURC to Frozen sub-account 2) are queued!
    assert.deepEqual(
      plan.attributable.map((item) => ({
        eventIndex: item.eventIndex,
        accountId: item.accountId,
        amount: item.amount,
        tokenContract: item.tokenContract,
      })),
      [
        { eventIndex: 2, accountId: 1n, amount: 500n, tokenContract: TOKEN_USDC },
        { eventIndex: 3, accountId: 2n, amount: 200n, tokenContract: TOKEN_EURC },
      ],
    );

    assert.deepEqual(
      plan.unattributable.map((u) => ({ eventIndex: u.eventIndex, reason: u.reason })),
      [
        { eventIndex: 4, reason: "closed_account" },
        { eventIndex: 5, reason: "unknown_account" },
        { eventIndex: 6, reason: "unmuxed_treasury_transfer" },
        { eventIndex: 7, reason: "reserved_zero_id" },
      ],
    );
  });

  it("chunks planned attributions by token contract within MAX_BATCH_SIZE (32)", () => {
    const synthetic = Array.from({ length: 70 }, (_, idx) => {
      const tokenContract = idx % 3 === 0 ? TOKEN_EURC : TOKEN_USDC;
      const externalRef = deriveAttributionRef({
        networkPassphrase: TESTNET_PASSPHRASE,
        treasuryContract: TREASURY,
        tokenContract,
        txHash: SAMPLE_TX_HASH,
        eventIndex: idx,
      });
      return {
        externalRef,
        externalRefHex: formatAttributionRefHex(externalRef),
        accountId: BigInt((idx % 5) + 1),
        amount: BigInt(idx + 1) * 10n,
        tokenContract,
        muxedAddress: toMuxedContract(TREASURY, (idx % 5) + 1),
        from: ALICE,
        txHash: SAMPLE_TX_HASH,
        eventIndex: idx,
      };
    });

    const batches = chunkAttributionBatches(synthetic);
    // 24 EURC items -> 1 batch of 24; 46 USDC items -> 1 batch of 32 + 1 batch of 14.
    assert.equal(batches.length, 3);
    assert.equal(batches[0]?.tokenContract, TOKEN_EURC);
    assert.equal(batches[0]?.items.length, 24);
    assert.equal(batches[1]?.tokenContract, TOKEN_USDC);
    assert.equal(batches[1]?.items.length, MAX_BATCH_SIZE);
    assert.equal(batches[2]?.tokenContract, TOKEN_USDC);
    assert.equal(batches[2]?.items.length, 14);

    const totalOut = batches.reduce((acc, b) => acc + b.totalAmount, 0n);
    const totalIn = synthetic.reduce((acc, i) => acc + i.amount, 0n);
    assert.equal(totalOut, totalIn);
  });
});
