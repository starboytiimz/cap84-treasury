/**
 * Deterministic `BytesN<32>` attribution-reference derivation and transaction
 * event reconciliation planner for direct SEP-41 `W...` transfers.
 */

import { hash as sha256 } from "@stellar/stellar-sdk";

import { MAX_BATCH_SIZE } from "./abi.js";
import type { AccountStatusName, RefAttributionItemInput } from "./abi.js";
import {
  classifyInboundTokenTransfer,
  decodeSep41TransferEvent,
  normalizeContractEvent,
  tryDecodeTreasuryEvent,
} from "./events.js";
import type { DecodedTreasuryEvent, EventDecodeInput } from "./events.js";
import { decodeStrkey, encodeContract, StrkeyError } from "./strkey.js";
import { bytesToHex, hexToBytes, XdrError } from "./xdr.js";

export const ATTRIBUTION_REF_DOMAIN = "cap84-treasury:sep41-attribution:v1";

const TX_HASH_PATTERN = /^[0-9a-fA-F]{64}$/;

export interface AttributionRefSeed {
  /** Stellar network passphrase (e.g. `"Test SDF Network ; September 2015"`). */
  readonly networkPassphrase: string;
  /** Target treasury `C...` contract strkey. */
  readonly treasuryContract: string;
  /** SEP-41 token `C...` contract strkey. */
  readonly tokenContract: string;
  /** 64-character hex Stellar transaction hash. */
  readonly txHash: string;
  /** Zero-based index of the contract event within the transaction's event list. */
  readonly eventIndex: number;
}

function canonicalContractStrkey(address: string, label: string): string {
  const decoded = decodeStrkey(address);
  if (decoded.kind !== "contract") {
    throw new StrkeyError(`${label} must be a C... contract strkey, got ${decoded.kind}`);
  }
  return encodeContract(decoded.contractId);
}

/**
 * Computes a collision-resistant, domain-separated 32-byte `external_ref`
 * digest suitable for `Treasury::attribute_with_ref` and
 * `Treasury::attribute_batch_with_ref`.
 */
export function deriveAttributionRef(seed: AttributionRefSeed): Uint8Array {
  if (seed.networkPassphrase.trim().length === 0) {
    throw new RangeError("networkPassphrase must not be empty");
  }
  const treasury = canonicalContractStrkey(seed.treasuryContract, "treasuryContract");
  const token = canonicalContractStrkey(seed.tokenContract, "tokenContract");
  if (!TX_HASH_PATTERN.test(seed.txHash)) {
    throw new RangeError(`txHash must be a 64-character hex string, got "${seed.txHash}"`);
  }
  if (!Number.isSafeInteger(seed.eventIndex) || seed.eventIndex < 0) {
    throw new RangeError(`eventIndex must be a non-negative safe integer, got ${seed.eventIndex}`);
  }

  const normalizedTxHash = seed.txHash.toLowerCase();
  const framed: Uint8Array[] = [];
  // Length-prefixed framing prevents field-boundary ambiguity even when
  // custom network passphrases contain arbitrary characters.
  for (const field of [
    ATTRIBUTION_REF_DOMAIN,
    seed.networkPassphrase,
    treasury,
    token,
    normalizedTxHash,
    String(seed.eventIndex),
  ]) {
    const encoded = new TextEncoder().encode(field);
    const lenPrefix = new Uint8Array(4);
    new DataView(lenPrefix.buffer).setUint32(0, encoded.length, false);
    framed.push(lenPrefix, encoded);
  }

  const buffer = new Uint8Array(framed.reduce((n, part) => n + part.length, 0));
  let offset = 0;
  for (const part of framed) {
    buffer.set(part, offset);
    offset += part.length;
  }
  const digest = new Uint8Array(sha256(buffer));
  // Guard the contract's `ZeroAttributionRef` invariant defensively.
  if (digest.every((b) => b === 0)) {
    digest[31] = 1;
  }
  return digest;
}

export function formatAttributionRefHex(externalRef: Uint8Array): string {
  if (externalRef.length !== 32) {
    throw new RangeError(`externalRef must be 32 bytes, got ${externalRef.length}`);
  }
  if (externalRef.every((b) => b === 0)) {
    throw new RangeError("externalRef must not be 32 zero bytes (ZeroAttributionRef)");
  }
  return bytesToHex(externalRef);
}

export function parseAttributionRefHex(hex: string): Uint8Array {
  const clean = hex.startsWith("0x") || hex.startsWith("0X") ? hex.slice(2) : hex;
  if (clean.length !== 64) {
    throw new RangeError(`externalRef hex must be 64 hex chars (32 bytes), got ${clean.length}`);
  }
  let bytes: Uint8Array;
  try {
    bytes = hexToBytes(clean);
  } catch (err) {
    throw new RangeError((err as XdrError).message);
  }
  if (bytes.every((b) => b === 0)) {
    throw new RangeError("externalRef must not be 32 zero bytes (ZeroAttributionRef)");
  }
  return bytes;
}

// -------------------------------------------------- Reconciliation planner

export interface PlannedAttribution extends RefAttributionItemInput {
  readonly externalRefHex: string;
  readonly tokenContract: string;
  readonly muxedAddress: string;
  readonly from: string;
  readonly txHash: string;
  readonly eventIndex: number;
}

export type UnattributableTransferReason =
  | "unmuxed_treasury_transfer"
  | "reserved_zero_id"
  | "unknown_account"
  | "closed_account"
  | "non_positive_amount";

export interface UnattributableTransfer {
  readonly reason: UnattributableTransferReason;
  readonly tokenContract: string;
  readonly from: string;
  readonly amount: bigint;
  readonly accountId?: bigint;
  readonly muxedAddress?: string;
  readonly txHash: string;
  readonly eventIndex: number;
}

export interface TransactionReconciliationInput {
  readonly networkPassphrase: string;
  readonly treasuryContract: string;
  readonly txHash: string;
  /** Ordered contract events emitted by the transaction. */
  readonly events: readonly EventDecodeInput[];
  /**
   * Optional snapshot of known registered sub-account statuses. When supplied,
   * transfers to unknown or `Closed` ids are diverted to `unattributable`
   * (for `sweep_unattributed`) instead of failing an `attribute_batch_with_ref`
   * call. `Frozen` accounts remain attributable, matching contract semantics.
   */
  readonly knownAccounts?: ReadonlyMap<bigint, AccountStatusName>;
  /**
   * Optional set of lowercase 64-hex `external_ref` digests already committed
   * on-chain, allowing idempotent replay filtering before RPC simulation.
   */
  readonly alreadyAttributedRefs?: ReadonlySet<string>;
}

export interface TransactionReconciliationPlan {
  readonly treasuryEvents: readonly DecodedTreasuryEvent[];
  readonly attributable: readonly PlannedAttribution[];
  readonly unattributable: readonly UnattributableTransfer[];
  readonly skippedAlreadyAttributed: readonly PlannedAttribution[];
  /**
   * Count of SEP-41 `transfer` events to `W(treasury, id)` that were paired
   * 1-to-1 with an interactive `Deposited` event in the same transaction and
   * therefore require no `attribute_with_ref` follow-up.
   */
  readonly matchedInteractiveDeposits: number;
}

export interface TokenAttributionBatch {
  readonly tokenContract: string;
  readonly items: readonly PlannedAttribution[];
  readonly totalAmount: bigint;
}

function depositCorrelationKey(
  token: string,
  from: string,
  accountId: bigint,
  amount: bigint,
): string {
  return `${token}|${from}|${accountId.toString()}|${amount.toString()}`;
}

/**
 * Reconciles all contract events from a single Stellar transaction against
 * `treasuryContract`:
 *
 * 1. Decodes every `Treasury` event in the transaction.
 * 2. Pairs interactive `Deposited` events (`deposit` / `deposit_batch`) with
 *    their matching in-transaction SEP-41 `transfer` events so atomic deposits
 *    are never queued for secondary admin attribution.
 * 3. Derives deterministic `BytesN<32>` `externalRef` digests for remaining
 *    direct SEP-41 `W...` transfers (`Active` and `Frozen` accounts), while
 *    routing unmuxed, `id = 0`, `Closed`, or unregistered transfers into
 *    `unattributable` for `sweep_unattributed` handling.
 */
export function planTransactionReconciliation(
  input: TransactionReconciliationInput,
): TransactionReconciliationPlan {
  const treasury = canonicalContractStrkey(input.treasuryContract, "treasuryContract");
  if (!TX_HASH_PATTERN.test(input.txHash)) {
    throw new RangeError(`txHash must be a 64-character hex string, got "${input.txHash}"`);
  }
  const normalizedTxHash = input.txHash.toLowerCase();

  const normalizedEvents = input.events.map((ev) => normalizeContractEvent(ev));
  const treasuryEvents: DecodedTreasuryEvent[] = [];
  const interactiveDepositCounts = new Map<string, number>();

  for (const raw of normalizedEvents) {
    if (raw.contractId !== treasury) continue;
    const decoded = tryDecodeTreasuryEvent(raw, treasury);
    if (!decoded) continue;
    treasuryEvents.push(decoded);
    if (decoded.eventName === "deposited") {
      const key = depositCorrelationKey(
        decoded.token,
        decoded.from,
        decoded.accountId,
        decoded.amount,
      );
      interactiveDepositCounts.set(key, (interactiveDepositCounts.get(key) ?? 0) + 1);
    }
  }

  const attributable: PlannedAttribution[] = [];
  const unattributable: UnattributableTransfer[] = [];
  const skippedAlreadyAttributed: PlannedAttribution[] = [];
  let matchedInteractiveDeposits = 0;

  for (let eventIndex = 0; eventIndex < normalizedEvents.length; eventIndex++) {
    const raw = normalizedEvents[eventIndex]!;
    if (raw.contractId === undefined || raw.contractId === treasury) continue;

    const transfer = decodeSep41TransferEvent(raw);
    if (!transfer || transfer.tokenContract === undefined) continue;

    const classified = classifyInboundTokenTransfer(treasury, transfer);
    if (classified.kind === "unrelated") continue;

    if (transfer.amount <= 0n) {
      unattributable.push({
        reason: "non_positive_amount",
        tokenContract: transfer.tokenContract,
        from: transfer.from,
        amount: transfer.amount,
        ...(transfer.toMuxedId !== undefined ? { accountId: transfer.toMuxedId } : {}),
        txHash: normalizedTxHash,
        eventIndex,
      });
      continue;
    }

    if (classified.kind === "unmuxed_treasury_transfer") {
      unattributable.push({
        reason: "unmuxed_treasury_transfer",
        tokenContract: transfer.tokenContract,
        from: transfer.from,
        amount: transfer.amount,
        txHash: normalizedTxHash,
        eventIndex,
      });
      continue;
    }

    if (classified.kind === "reserved_zero_id") {
      unattributable.push({
        reason: "reserved_zero_id",
        tokenContract: transfer.tokenContract,
        from: transfer.from,
        amount: transfer.amount,
        accountId: 0n,
        muxedAddress: classified.muxedAddress,
        txHash: normalizedTxHash,
        eventIndex,
      });
      continue;
    }

    // Consume matching interactive `Deposited` event if one fired in the same tx.
    const corrKey = depositCorrelationKey(
      transfer.tokenContract,
      transfer.from,
      classified.accountId,
      transfer.amount,
    );
    const pendingInteractive = interactiveDepositCounts.get(corrKey) ?? 0;
    if (pendingInteractive > 0) {
      interactiveDepositCounts.set(corrKey, pendingInteractive - 1);
      matchedInteractiveDeposits += 1;
      continue;
    }

    if (input.knownAccounts !== undefined) {
      const status = input.knownAccounts.get(classified.accountId);
      if (status === undefined) {
        unattributable.push({
          reason: "unknown_account",
          tokenContract: transfer.tokenContract,
          from: transfer.from,
          amount: transfer.amount,
          accountId: classified.accountId,
          muxedAddress: classified.muxedAddress,
          txHash: normalizedTxHash,
          eventIndex,
        });
        continue;
      }
      if (status === "Closed") {
        unattributable.push({
          reason: "closed_account",
          tokenContract: transfer.tokenContract,
          from: transfer.from,
          amount: transfer.amount,
          accountId: classified.accountId,
          muxedAddress: classified.muxedAddress,
          txHash: normalizedTxHash,
          eventIndex,
        });
        continue;
      }
    }

    const externalRef = deriveAttributionRef({
      networkPassphrase: input.networkPassphrase,
      treasuryContract: treasury,
      tokenContract: transfer.tokenContract,
      txHash: normalizedTxHash,
      eventIndex,
    });
    const externalRefHex = formatAttributionRefHex(externalRef);

    const planned: PlannedAttribution = {
      externalRef,
      externalRefHex,
      accountId: classified.accountId,
      amount: transfer.amount,
      tokenContract: transfer.tokenContract,
      muxedAddress: classified.muxedAddress,
      from: transfer.from,
      txHash: normalizedTxHash,
      eventIndex,
    };

    if (input.alreadyAttributedRefs?.has(externalRefHex)) {
      skippedAlreadyAttributed.push(planned);
    } else {
      attributable.push(planned);
    }
  }

  return {
    treasuryEvents,
    attributable,
    unattributable,
    skippedAlreadyAttributed,
    matchedInteractiveDeposits,
  };
}

/**
 * Groups planned attributions by token contract and partitions each token's
 * queue into `1..=MAX_BATCH_SIZE` (`32`) chunks ready for
 * `Treasury::attribute_batch_with_ref`.
 */
export function chunkAttributionBatches(
  items: readonly PlannedAttribution[],
  maxBatchSize: number = MAX_BATCH_SIZE,
): ReadonlyArray<TokenAttributionBatch> {
  if (!Number.isInteger(maxBatchSize) || maxBatchSize < 1 || maxBatchSize > MAX_BATCH_SIZE) {
    throw new RangeError(
      `maxBatchSize must be an integer in 1..=${MAX_BATCH_SIZE}, got ${maxBatchSize}`,
    );
  }
  const byToken = new Map<string, PlannedAttribution[]>();
  for (const item of items) {
    let bucket = byToken.get(item.tokenContract);
    if (!bucket) {
      bucket = [];
      byToken.set(item.tokenContract, bucket);
    }
    bucket.push(item);
  }

  const batches: TokenAttributionBatch[] = [];
  for (const [tokenContract, bucket] of byToken) {
    for (let offset = 0; offset < bucket.length; offset += maxBatchSize) {
      const slice = bucket.slice(offset, offset + maxBatchSize);
      let totalAmount = 0n;
      for (const leg of slice) {
        totalAmount += leg.amount;
      }
      batches.push({
        tokenContract,
        items: slice,
        totalAmount,
      });
    }
  }
  return batches;
}
