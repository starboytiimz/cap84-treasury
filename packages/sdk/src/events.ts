/**
 * Typed Protocol 30 Soroban event decoders for `Treasury` (`#[contractevent]`)
 * and SEP-41 / Stellar Asset Contract v2 muxed `transfer` events.
 */

import { AccountStatusCode, FIRST_ACCOUNT_ID, TREASURY_EVENTS } from "./abi.js";
import type { AccountStatusName, PayoutTargetRecord, TreasuryEventName } from "./abi.js";
import { toMuxedContract } from "./muxed.js";
import { decodeStrkey, encodeAccount, encodeContract, encodeMuxedAccount } from "./strkey.js";
import {
  decodeContractEventBase64,
  decodeContractEventXdr,
  decodeScValBase64,
  expectScAddress,
  expectScBool,
  expectScBytes,
  expectScI128,
  expectScString,
  expectScSymbol,
  expectScSymbolMap,
  expectScU32,
  expectScU64,
  XdrError,
} from "./xdr.js";
import type { RawContractEvent, ScValNode } from "./xdr.js";

/**
 * Shape returned by Soroban JSON-RPC `getEvents` responses, where each topic
 * and the event value are base64-encoded `ScVal` XDR payloads.
 */
export interface RpcEventEnvelope {
  readonly contractId?: string;
  readonly type?: "system" | "contract" | "diagnostic";
  readonly topic: readonly string[];
  readonly value: string;
}

export type EventDecodeInput = RawContractEvent | RpcEventEnvelope | Uint8Array | string;

function isRpcEnvelope(input: EventDecodeInput): input is RpcEventEnvelope {
  return (
    typeof input === "object" &&
    !(input instanceof Uint8Array) &&
    "topic" in input &&
    "value" in input
  );
}

/**
 * Normalizes any supported Soroban event representation (raw `ContractEvent`
 * XDR bytes/base64, `RawContractEvent`, or JSON-RPC `{ topic, value }` base64
 * envelope) into a `RawContractEvent`.
 */
export function normalizeContractEvent(input: EventDecodeInput): RawContractEvent {
  if (typeof input === "string") {
    return decodeContractEventBase64(input);
  }
  if (input instanceof Uint8Array) {
    return decodeContractEventXdr(input);
  }
  if (isRpcEnvelope(input)) {
    const topics = input.topic.map((b64) => decodeScValBase64(b64));
    const data = decodeScValBase64(input.value);
    const eventType = input.type ?? "contract";
    if (input.contractId !== undefined) {
      const dec = decodeStrkey(input.contractId);
      if (dec.kind !== "contract") {
        throw new XdrError(`RPC event contractId must be a C... strkey, got ${dec.kind}`);
      }
      return {
        contractId: encodeContract(dec.contractId),
        eventType,
        topics,
        data,
      };
    }
    return { eventType, topics, data };
  }
  return input;
}

function parseAccountStatusCode(code: number): AccountStatusName {
  switch (code) {
    case AccountStatusCode.Active:
      return "Active";
    case AccountStatusCode.Frozen:
      return "Frozen";
    case AccountStatusCode.Closed:
      return "Closed";
    default:
      throw new XdrError(`unknown AccountStatus discriminant: ${code}`);
  }
}

function optionalScNode(node: ScValNode | undefined): ScValNode | undefined {
  if (node === undefined || node.kind === "void") return undefined;
  return node;
}

function deriveOptionalSubAccountW(
  contractId: string | undefined,
  accountId: bigint,
): string | undefined {
  if (contractId === undefined) return undefined;
  return toMuxedContract(contractId, accountId);
}

// -------------------------------------------------- Treasury event union

interface TreasuryEventBase<K extends TreasuryEventName> {
  readonly eventName: K;
  readonly contractId?: string;
}

export type DecodedTreasuryEvent =
  | (TreasuryEventBase<"account_opened"> & {
      readonly accountId: bigint;
      readonly muxedAddress?: string;
      readonly owner: string;
    })
  | (TreasuryEventBase<"account_transferred"> & {
      readonly accountId: bigint;
      readonly muxedAddress?: string;
      readonly previousOwner: string;
      readonly newOwner: string;
    })
  | (TreasuryEventBase<"account_label_updated"> & {
      readonly accountId: bigint;
      readonly muxedAddress?: string;
      readonly label?: string;
    })
  | (TreasuryEventBase<"operator_updated"> & {
      readonly accountId: bigint;
      readonly muxedAddress?: string;
      readonly operator?: string;
    })
  | (TreasuryEventBase<"account_status_changed"> & {
      readonly accountId: bigint;
      readonly muxedAddress?: string;
      readonly status: AccountStatusName;
      readonly actor: string;
    })
  | (TreasuryEventBase<"payout_allowlist_mode_changed"> & {
      readonly accountId: bigint;
      readonly muxedAddress?: string;
      readonly enabled: boolean;
    })
  | (TreasuryEventBase<"payout_destination_added"> & {
      readonly accountId: bigint;
      readonly muxedAddress?: string;
      readonly target: PayoutTargetRecord;
    })
  | (TreasuryEventBase<"payout_destination_removed"> & {
      readonly accountId: bigint;
      readonly muxedAddress?: string;
      readonly target: PayoutTargetRecord;
    })
  | (TreasuryEventBase<"payout_destinations_cleared"> & {
      readonly accountId: bigint;
      readonly muxedAddress?: string;
      readonly removedCount: number;
    })
  | (TreasuryEventBase<"operator_spend_limit_updated"> & {
      readonly accountId: bigint;
      readonly muxedAddress?: string;
      readonly token: string;
      readonly maxPerOp: bigint;
    })
  | (TreasuryEventBase<"outflow_budget_updated"> & {
      readonly accountId: bigint;
      readonly muxedAddress?: string;
      readonly token: string;
      /** Zero when the budget was cleared. */
      readonly windowLedgers: number;
      /** Zero when the budget was cleared. */
      readonly maxAmount: bigint;
    })
  | (TreasuryEventBase<"deposited"> & {
      readonly accountId: bigint;
      readonly muxedAddress?: string;
      readonly token: string;
      readonly from: string;
      readonly amount: bigint;
      readonly balance: bigint;
    })
  | (TreasuryEventBase<"split_rule_updated"> & {
      readonly accountId: bigint;
      readonly muxedAddress?: string;
      readonly enabled: boolean;
    })
  | (TreasuryEventBase<"sweep_limit_updated"> & {
      readonly token: string;
      readonly maxPerOp: bigint;
      readonly admin: string;
    })
  | (TreasuryEventBase<"withdrawn"> & {
      readonly accountId: bigint;
      readonly muxedAddress?: string;
      readonly token: string;
      readonly to: string;
      readonly toMuxedId?: bigint;
      readonly toFormatted: string;
      readonly amount: bigint;
      readonly balance: bigint;
    })
  | (TreasuryEventBase<"internal_transferred"> & {
      readonly fromAccountId: bigint;
      readonly toAccountId: bigint;
      readonly fromMuxedAddress?: string;
      readonly toMuxedAddress?: string;
      readonly token: string;
      readonly caller: string;
      readonly amount: bigint;
      readonly fromBalance: bigint;
      readonly toBalance: bigint;
    })
  | (TreasuryEventBase<"attributed"> & {
      readonly accountId: bigint;
      readonly muxedAddress?: string;
      readonly token: string;
      readonly amount: bigint;
      readonly balance: bigint;
    })
  | (TreasuryEventBase<"attributed_with_ref"> & {
      readonly externalRef: Uint8Array;
      readonly accountId: bigint;
      readonly muxedAddress?: string;
      readonly token: string;
      readonly amount: bigint;
      readonly balance: bigint;
    })
  | (TreasuryEventBase<"unattributed_swept"> & {
      readonly token: string;
      readonly to: string;
      readonly toMuxedId?: bigint;
      readonly toFormatted: string;
      readonly amount: bigint;
      readonly remainingUnattributed: bigint;
      readonly admin: string;
    })
  | (TreasuryEventBase<"allowlist_mode_changed"> & {
      readonly enabled: boolean;
      readonly admin: string;
    })
  | (TreasuryEventBase<"token_configured"> & {
      readonly token: string;
      readonly allowed: boolean;
      readonly minDeposit: bigint;
      readonly maxDeposit: bigint;
      readonly admin: string;
    })
  | (TreasuryEventBase<"token_config_removed"> & {
      readonly token: string;
      readonly admin: string;
    })
  | (TreasuryEventBase<"pause_changed"> & {
      readonly paused: boolean;
      readonly admin: string;
    })
  | (TreasuryEventBase<"admin_proposed"> & {
      readonly admin: string;
      readonly proposed: string;
    })
  | (TreasuryEventBase<"admin_changed"> & {
      readonly previous: string;
      readonly current: string;
    });

function formatOptionalMuxedDestination(baseAddress: string, muxedId?: bigint): string {
  if (muxedId === undefined) return baseAddress;
  const decoded = decodeStrkey(baseAddress);
  if (decoded.kind === "contract") {
    return toMuxedContract(baseAddress, muxedId);
  }
  if (decoded.kind === "account") {
    return encodeMuxedAccount(decoded.key, muxedId);
  }
  return baseAddress;
}

function withBase<K extends TreasuryEventName>(
  eventName: K,
  contractId: string | undefined,
): TreasuryEventBase<K> {
  return contractId !== undefined ? { eventName, contractId } : { eventName };
}

function withMuxed(muxedAddress: string | undefined): { readonly muxedAddress?: string } {
  return muxedAddress !== undefined ? { muxedAddress } : {};
}

/**
 * Decodes a Soroban `#[contractevent]` emitted by `Treasury`, verifying topic
 * arity, contract address (when `expectedTreasuryContract` is supplied), and
 * sparse `ScMap` field types against `TREASURY_EVENTS`.
 */
export function decodeTreasuryEvent(
  input: EventDecodeInput,
  expectedTreasuryContract?: string,
): DecodedTreasuryEvent {
  const raw = normalizeContractEvent(input);
  let canonicalExpected: string | undefined;
  if (expectedTreasuryContract !== undefined) {
    const dec = decodeStrkey(expectedTreasuryContract);
    if (dec.kind !== "contract") {
      throw new XdrError(`expectedTreasuryContract must be a C... strkey, got ${dec.kind}`);
    }
    canonicalExpected = encodeContract(dec.contractId);
    if (raw.contractId !== undefined && raw.contractId !== canonicalExpected) {
      throw new XdrError(
        `event contractId ${raw.contractId} does not match treasury ${canonicalExpected}`,
      );
    }
  }
  if (raw.eventType !== "contract") {
    throw new XdrError(`expected contract event type, got ${raw.eventType}`);
  }
  if (raw.topics.length === 0) {
    throw new XdrError("treasury event has no topics");
  }

  const topic0 = expectScSymbol(raw.topics[0], "topic[0]");
  if (!(topic0 in TREASURY_EVENTS)) {
    throw new XdrError(`unknown treasury event topic[0]: "${topic0}"`);
  }
  const eventName = topic0 as TreasuryEventName;
  const spec = TREASURY_EVENTS[eventName];
  const expectedTopicLen = 1 + spec.indexedTopics.length;
  if (raw.topics.length !== expectedTopicLen) {
    throw new XdrError(
      `treasury event "${eventName}" expected ${expectedTopicLen} topics, got ${raw.topics.length}`,
    );
  }

  const contractId = raw.contractId ?? canonicalExpected;
  const fields = expectScSymbolMap(raw.data, `${eventName} data`);

  switch (eventName) {
    case "account_opened": {
      const accountId = expectScU64(raw.topics[1], "account_id");
      const owner = expectScAddress(fields.get("owner"), "owner").address;
      return {
        ...withBase(eventName, contractId),
        accountId,
        ...withMuxed(deriveOptionalSubAccountW(contractId, accountId)),
        owner,
      };
    }
    case "account_transferred": {
      const accountId = expectScU64(raw.topics[1], "account_id");
      const previousOwner = expectScAddress(fields.get("previous_owner"), "previous_owner").address;
      const newOwner = expectScAddress(fields.get("new_owner"), "new_owner").address;
      return {
        ...withBase(eventName, contractId),
        accountId,
        ...withMuxed(deriveOptionalSubAccountW(contractId, accountId)),
        previousOwner,
        newOwner,
      };
    }
    case "account_label_updated": {
      const accountId = expectScU64(raw.topics[1], "account_id");
      const labelNode = optionalScNode(fields.get("label"));
      const label = labelNode !== undefined ? expectScString(labelNode, "label") : undefined;
      return {
        ...withBase(eventName, contractId),
        accountId,
        ...withMuxed(deriveOptionalSubAccountW(contractId, accountId)),
        ...(label !== undefined ? { label } : {}),
      };
    }
    case "operator_updated": {
      const accountId = expectScU64(raw.topics[1], "account_id");
      const opNode = optionalScNode(fields.get("operator"));
      const operator = opNode !== undefined ? expectScAddress(opNode, "operator").address : undefined;
      return {
        ...withBase(eventName, contractId),
        accountId,
        ...withMuxed(deriveOptionalSubAccountW(contractId, accountId)),
        ...(operator !== undefined ? { operator } : {}),
      };
    }
    case "account_status_changed": {
      const accountId = expectScU64(raw.topics[1], "account_id");
      const status = parseAccountStatusCode(expectScU32(fields.get("status"), "status"));
      const actor = expectScAddress(fields.get("actor"), "actor").address;
      return {
        ...withBase(eventName, contractId),
        accountId,
        ...withMuxed(deriveOptionalSubAccountW(contractId, accountId)),
        status,
        actor,
      };
    }
    case "payout_allowlist_mode_changed": {
      const accountId = expectScU64(raw.topics[1], "account_id");
      const enabled = expectScBool(fields.get("enabled"), "enabled");
      return {
        ...withBase(eventName, contractId),
        accountId,
        ...withMuxed(deriveOptionalSubAccountW(contractId, accountId)),
        enabled,
      };
    }
    case "payout_destination_added":
    case "payout_destination_removed": {
      const accountId = expectScU64(raw.topics[1], "account_id");
      const address = expectScAddress(fields.get("address"), "address").address;
      const muxedNode = optionalScNode(fields.get("muxed_id"));
      const muxedId = muxedNode !== undefined ? expectScU64(muxedNode, "muxed_id") : undefined;
      const target: PayoutTargetRecord =
        muxedId !== undefined ? { address, muxedId } : { address };
      return {
        ...withBase(eventName, contractId),
        accountId,
        ...withMuxed(deriveOptionalSubAccountW(contractId, accountId)),
        target,
      };
    }
    case "payout_destinations_cleared": {
      const accountId = expectScU64(raw.topics[1], "account_id");
      const removedCount = expectScU32(fields.get("removed_count"), "removed_count");
      return {
        ...withBase(eventName, contractId),
        accountId,
        ...withMuxed(deriveOptionalSubAccountW(contractId, accountId)),
        removedCount,
      };
    }
    case "operator_spend_limit_updated": {
      const accountId = expectScU64(raw.topics[1], "account_id");
      const token = expectScAddress(raw.topics[2], "token").address;
      const maxPerOp = expectScI128(fields.get("max_per_op"), "max_per_op");
      return {
        ...withBase(eventName, contractId),
        accountId,
        ...withMuxed(deriveOptionalSubAccountW(contractId, accountId)),
        token,
        maxPerOp,
      };
    }
    case "outflow_budget_updated": {
      const accountId = expectScU64(raw.topics[1], "account_id");
      const token = expectScAddress(raw.topics[2], "token").address;
      const windowLedgers = expectScU32(fields.get("window_ledgers"), "window_ledgers");
      const maxAmount = expectScI128(fields.get("max_amount"), "max_amount");
      return {
        ...withBase(eventName, contractId),
        accountId,
        ...withMuxed(deriveOptionalSubAccountW(contractId, accountId)),
        token,
        windowLedgers,
        maxAmount,
      };
    }
    case "deposited": {
      const accountId = expectScU64(raw.topics[1], "account_id");
      const token = expectScAddress(raw.topics[2], "token").address;
      const from = expectScAddress(fields.get("from"), "from").address;
      const amount = expectScI128(fields.get("amount"), "amount");
      const balance = expectScI128(fields.get("balance"), "balance");
      return {
        ...withBase(eventName, contractId),
        accountId,
        ...withMuxed(deriveOptionalSubAccountW(contractId, accountId)),
        token,
        from,
        amount,
        balance,
      };
    }
    case "split_rule_updated": {
      const accountId = expectScU64(raw.topics[1], "account_id");
      return {
        ...withBase(eventName, contractId),
        accountId,
        ...withMuxed(deriveOptionalSubAccountW(contractId, accountId)),
        enabled: expectScBool(fields.get("enabled"), "enabled"),
      };
    }
    case "sweep_limit_updated":
      return {
        ...withBase(eventName, contractId),
        token: expectScAddress(raw.topics[1], "token").address,
        maxPerOp: expectScI128(fields.get("max_per_op"), "max_per_op"),
        admin: expectScAddress(fields.get("admin"), "admin").address,
      };
    case "withdrawn": {
      const accountId = expectScU64(raw.topics[1], "account_id");
      const token = expectScAddress(raw.topics[2], "token").address;
      const to = expectScAddress(fields.get("to"), "to").address;
      const muxedNode = optionalScNode(fields.get("to_muxed_id"));
      const toMuxedId =
        muxedNode !== undefined ? expectScU64(muxedNode, "to_muxed_id") : undefined;
      return {
        ...withBase(eventName, contractId),
        accountId,
        ...withMuxed(deriveOptionalSubAccountW(contractId, accountId)),
        token,
        to,
        ...(toMuxedId !== undefined ? { toMuxedId } : {}),
        toFormatted: formatOptionalMuxedDestination(to, toMuxedId),
        amount: expectScI128(fields.get("amount"), "amount"),
        balance: expectScI128(fields.get("balance"), "balance"),
      };
    }
    case "internal_transferred": {
      const fromAccountId = expectScU64(raw.topics[1], "from_account_id");
      const toAccountId = expectScU64(raw.topics[2], "to_account_id");
      const token = expectScAddress(raw.topics[3], "token").address;
      const fromMuxed = deriveOptionalSubAccountW(contractId, fromAccountId);
      const toMuxed = deriveOptionalSubAccountW(contractId, toAccountId);
      return {
        ...withBase(eventName, contractId),
        fromAccountId,
        toAccountId,
        ...(fromMuxed !== undefined ? { fromMuxedAddress: fromMuxed } : {}),
        ...(toMuxed !== undefined ? { toMuxedAddress: toMuxed } : {}),
        token,
        caller: expectScAddress(fields.get("caller"), "caller").address,
        amount: expectScI128(fields.get("amount"), "amount"),
        fromBalance: expectScI128(fields.get("from_balance"), "from_balance"),
        toBalance: expectScI128(fields.get("to_balance"), "to_balance"),
      };
    }
    case "attributed": {
      const accountId = expectScU64(raw.topics[1], "account_id");
      const token = expectScAddress(raw.topics[2], "token").address;
      return {
        ...withBase(eventName, contractId),
        accountId,
        ...withMuxed(deriveOptionalSubAccountW(contractId, accountId)),
        token,
        amount: expectScI128(fields.get("amount"), "amount"),
        balance: expectScI128(fields.get("balance"), "balance"),
      };
    }
    case "attributed_with_ref": {
      const externalRef = expectScBytes(raw.topics[1], 32, "external_ref");
      const accountId = expectScU64(raw.topics[2], "account_id");
      const token = expectScAddress(raw.topics[3], "token").address;
      return {
        ...withBase(eventName, contractId),
        externalRef,
        accountId,
        ...withMuxed(deriveOptionalSubAccountW(contractId, accountId)),
        token,
        amount: expectScI128(fields.get("amount"), "amount"),
        balance: expectScI128(fields.get("balance"), "balance"),
      };
    }
    case "unattributed_swept": {
      const token = expectScAddress(raw.topics[1], "token").address;
      const to = expectScAddress(fields.get("to"), "to").address;
      const muxedNode = optionalScNode(fields.get("to_muxed_id"));
      const toMuxedId =
        muxedNode !== undefined ? expectScU64(muxedNode, "to_muxed_id") : undefined;
      return {
        ...withBase(eventName, contractId),
        token,
        to,
        ...(toMuxedId !== undefined ? { toMuxedId } : {}),
        toFormatted: formatOptionalMuxedDestination(to, toMuxedId),
        amount: expectScI128(fields.get("amount"), "amount"),
        remainingUnattributed: expectScI128(
          fields.get("remaining_unattributed"),
          "remaining_unattributed",
        ),
        admin: expectScAddress(fields.get("admin"), "admin").address,
      };
    }
    case "allowlist_mode_changed":
      return {
        ...withBase(eventName, contractId),
        enabled: expectScBool(fields.get("enabled"), "enabled"),
        admin: expectScAddress(fields.get("admin"), "admin").address,
      };
    case "token_configured":
      return {
        ...withBase(eventName, contractId),
        token: expectScAddress(raw.topics[1], "token").address,
        allowed: expectScBool(fields.get("allowed"), "allowed"),
        minDeposit: expectScI128(fields.get("min_deposit"), "min_deposit"),
        maxDeposit: expectScI128(fields.get("max_deposit"), "max_deposit"),
        admin: expectScAddress(fields.get("admin"), "admin").address,
      };
    case "token_config_removed":
      return {
        ...withBase(eventName, contractId),
        token: expectScAddress(raw.topics[1], "token").address,
        admin: expectScAddress(fields.get("admin"), "admin").address,
      };
    case "pause_changed":
      return {
        ...withBase(eventName, contractId),
        paused: expectScBool(fields.get("paused"), "paused"),
        admin: expectScAddress(fields.get("admin"), "admin").address,
      };
    case "admin_proposed":
      return {
        ...withBase(eventName, contractId),
        admin: expectScAddress(fields.get("admin"), "admin").address,
        proposed: expectScAddress(fields.get("proposed"), "proposed").address,
      };
    case "admin_changed":
      return {
        ...withBase(eventName, contractId),
        previous: expectScAddress(fields.get("previous"), "previous").address,
        current: expectScAddress(fields.get("current"), "current").address,
      };
  }
}

/**
 * Non-throwing variant of `decodeTreasuryEvent` for mixed transaction event
 * streams containing token, system, or third-party contract events.
 */
export function tryDecodeTreasuryEvent(
  input: EventDecodeInput,
  expectedTreasuryContract?: string,
): DecodedTreasuryEvent | undefined {
  try {
    return decodeTreasuryEvent(input, expectedTreasuryContract);
  } catch {
    return undefined;
  }
}

// -------------------------------------------------- SEP-41 / SAC transfer events

export interface Sep41TransferEvent {
  readonly tokenContract?: string;
  readonly from: string;
  /** Canonical base `G...` or `C...` recipient address. */
  readonly to: string;
  /** CAP-0084 (`W...`) or SEP-23 (`M...`) routing memo id when present. */
  readonly toMuxedId?: bigint;
  /** Full `W...` or `M...` strkey when `toMuxedId` is present, else `to`. */
  readonly toDestination: string;
  readonly amount: bigint;
  /** Optional SEP-0011 asset identifier emitted as `topic[3]` by Stellar Asset Contracts. */
  readonly sep11Asset?: string;
}

/**
 * Decodes a Protocol 30 SEP-41 or Stellar Asset Contract v2 `transfer` event.
 *
 * Supports:
 * - 3-topic custom SEP-41 events (`["transfer", from, to]`)
 * - 4-topic Stellar Asset Contract events (`["transfer", from, to, sep11_asset]`)
 * - CAP-0067 / CAP-0084 muxed map payloads (`{ amount: i128, to_muxed_id?: u64 }`)
 * - Plain `i128` amount payloads emitted for unmuxed transfers
 *
 * Returns `undefined` when the event is not a token `transfer` event.
 */
export function decodeSep41TransferEvent(input: EventDecodeInput): Sep41TransferEvent | undefined {
  let raw: RawContractEvent;
  try {
    raw = normalizeContractEvent(input);
  } catch {
    return undefined;
  }
  if (raw.eventType !== "contract") return undefined;
  if (raw.topics.length !== 3 && raw.topics.length !== 4) return undefined;

  const t0 = raw.topics[0];
  if (!t0 || t0.kind !== "symbol" || t0.value !== "transfer") return undefined;

  const fromNode = raw.topics[1];
  const toNode = raw.topics[2];
  if (!fromNode || fromNode.kind !== "address" || !toNode || toNode.kind !== "address") {
    return undefined;
  }

  let sep11Asset: string | undefined;
  if (raw.topics.length === 4) {
    const assetTopic = raw.topics[3];
    if (!assetTopic || assetTopic.kind !== "string") return undefined;
    sep11Asset = assetTopic.value;
  }

  let amount: bigint;
  let mapMuxedId: bigint | undefined;
  if (raw.data.kind === "i128") {
    amount = raw.data.value;
  } else if (raw.data.kind === "map") {
    let fields: ReadonlyMap<string, ScValNode>;
    try {
      fields = expectScSymbolMap(raw.data, "SEP-41 transfer data");
    } catch {
      return undefined;
    }
    const amtNode = fields.get("amount");
    if (!amtNode || amtNode.kind !== "i128") return undefined;
    amount = amtNode.value;

    const muxedNode = optionalScNode(fields.get("to_muxed_id"));
    if (muxedNode !== undefined) {
      if (muxedNode.kind !== "u64") return undefined;
      mapMuxedId = muxedNode.value;
    }
  } else {
    return undefined;
  }

  const toMuxedId = mapMuxedId ?? toNode.muxedId;
  if (
    mapMuxedId !== undefined &&
    toNode.muxedId !== undefined &&
    mapMuxedId !== toNode.muxedId
  ) {
    throw new XdrError(
      `conflicting muxed ids in SEP-41 transfer event (${toNode.muxedId} vs ${mapMuxedId})`,
    );
  }

  const toBase = toNode.baseAddress;
  const toDestination = formatOptionalMuxedDestination(toBase, toMuxedId);

  return {
    ...(raw.contractId !== undefined ? { tokenContract: raw.contractId } : {}),
    from: fromNode.baseAddress,
    to: toBase,
    ...(toMuxedId !== undefined ? { toMuxedId } : {}),
    toDestination,
    amount,
    ...(sep11Asset !== undefined ? { sep11Asset } : {}),
  };
}

export type InboundTransferClassification =
  | { readonly kind: "unrelated" }
  | {
      readonly kind: "unmuxed_treasury_transfer";
      readonly treasuryContract: string;
      readonly amount: bigint;
    }
  | {
      readonly kind: "reserved_zero_id";
      readonly treasuryContract: string;
      readonly muxedAddress: string;
      readonly amount: bigint;
    }
  | {
      readonly kind: "muxed_subaccount_transfer";
      readonly treasuryContract: string;
      readonly accountId: bigint;
      readonly muxedAddress: string;
      readonly amount: bigint;
    };

/**
 * Classifies a decoded SEP-41 `transfer` event relative to `treasuryContract`.
 */
export function classifyInboundTokenTransfer(
  treasuryContract: string,
  transfer: Sep41TransferEvent,
): InboundTransferClassification {
  const dec = decodeStrkey(treasuryContract);
  if (dec.kind !== "contract") {
    throw new XdrError(`treasuryContract must be a C... strkey, got ${dec.kind}`);
  }
  const canonicalTreasury = encodeContract(dec.contractId);
  if (transfer.to !== canonicalTreasury) {
    return { kind: "unrelated" };
  }
  if (transfer.toMuxedId === undefined) {
    return {
      kind: "unmuxed_treasury_transfer",
      treasuryContract: canonicalTreasury,
      amount: transfer.amount,
    };
  }
  const muxedAddress = toMuxedContract(canonicalTreasury, transfer.toMuxedId);
  if (transfer.toMuxedId < FIRST_ACCOUNT_ID) {
    return {
      kind: "reserved_zero_id",
      treasuryContract: canonicalTreasury,
      muxedAddress,
      amount: transfer.amount,
    };
  }
  return {
    kind: "muxed_subaccount_transfer",
    treasuryContract: canonicalTreasury,
    accountId: transfer.toMuxedId,
    muxedAddress,
    amount: transfer.amount,
  };
}

/** Normalizes an account or contract strkey for comparisons. */
export function normalizeBaseStrkey(address: string): string {
  const dec = decodeStrkey(address);
  switch (dec.kind) {
    case "account":
    case "muxedAccount":
      return encodeAccount(dec.key);
    case "contract":
    case "muxedContract":
      return encodeContract(dec.contractId);
  }
}
