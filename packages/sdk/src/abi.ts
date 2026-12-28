/**
 * Protocol 30 CAP-0084 treasury contract constants, error codes, event schemas,
 * and shared input validators mirroring `contracts/treasury`.
 */

export const FIRST_ACCOUNT_ID = 1n;
export const MAX_LABEL_LEN = 64;
export const MAX_ACCOUNTS_PER_OWNER = 256;
export const MAX_PAGE_LIMIT = 50;
export const MAX_BATCH_SIZE = 32;

/** Ledgers per day at the 5 second close time the contract's TTLs assume. */
export const LEDGERS_PER_DAY = 17_280;

/** Longest rolling outflow window `set_outflow_budget` accepts (30 days). */
export const MAX_OUTFLOW_WINDOW_LEDGERS = 30 * LEDGERS_PER_DAY;
export const MAX_PAYOUT_DESTINATIONS = 32;
export const MAX_TRACKED_TOKENS = 64;
export const MAX_SPLIT_FEE_BPS = 1_000;

/**
 * Public `#[contracterror]` codes from `contracts/treasury/src/errors.rs`.
 * Existing numeric codes are part of the immutable on-chain ABI.
 */
export const TreasuryErrorCode = {
  NotMuxed: 1,
  WrongTreasury: 2,
  UnknownAccount: 3,
  InvalidAmount: 4,
  InsufficientBalance: 5,
  Paused: 6,
  NotPendingAdmin: 7,
  TransferMismatch: 8,
  InsufficientUnattributed: 9,
  IdSpaceExhausted: 10,
  SameOwner: 11,
  AccountFrozen: 12,
  AccountClosed: 13,
  NonZeroBalance: 14,
  InvalidLabel: 15,
  NotAuthorized: 16,
  InvalidOperator: 17,
  OwnerAccountLimit: 18,
  InvalidPageLimit: 19,
  SelfTransfer: 20,
  EmptyBatch: 21,
  BatchTooLarge: 22,
  ArithmeticOverflow: 23,
  TokenNotAllowed: 24,
  DepositBelowMinimum: 25,
  DepositAboveMaximum: 26,
  InvalidTokenConfig: 27,
  PayoutDestinationNotAllowed: 28,
  DuplicatePayoutDestination: 29,
  PayoutDestinationNotFound: 30,
  PayoutDestinationLimit: 31,
  OperatorSpendLimitExceeded: 32,
  InvalidSpendLimit: 33,
  DuplicateAttributionRef: 34,
  ZeroAttributionRef: 35,
  TrackedTokenLimit: 36,
  InvalidSplitRule: 37,
  SplitRuleMissing: 38,
  SweepLimitExceeded: 39,
  InvalidOutflowBudget: 40,
  OutflowBudgetExceeded: 41,
} as const;

export type TreasuryErrorName = keyof typeof TreasuryErrorCode;
export type TreasuryErrorCodeNumber = (typeof TreasuryErrorCode)[TreasuryErrorName];

export interface TreasuryErrorInfo {
  readonly code: TreasuryErrorCodeNumber;
  readonly name: TreasuryErrorName;
  readonly description: string;
}

const ERROR_DESCRIPTIONS: Record<TreasuryErrorName, string> = {
  NotMuxed: "Destination is a plain G.../C... address without a CAP-0084 routing id.",
  WrongTreasury: "Destination muxed address points to a different contract or M... account.",
  UnknownAccount: "Sub-account routing id is not registered in this treasury.",
  InvalidAmount: "Transfer, deposit, attribution, or withdrawal amount must be strictly positive.",
  InsufficientBalance: "Sub-account balance in the requested token is lower than the debit amount.",
  Paused: "Treasury state-changing user entry points are currently paused by the admin.",
  NotPendingAdmin: "No admin handover is pending, or the caller is not the proposed admin.",
  TransferMismatch: "Token balance delta did not match the requested transfer amount.",
  InsufficientUnattributed: "Requested attribution or sweep exceeds unattributed token holdings.",
  IdSpaceExhausted: "Sequential u64 sub-account routing id space is exhausted.",
  SameOwner: "Cannot transfer sub-account ownership to its current owner.",
  AccountFrozen: "Sub-account is frozen by the admin; deposits, payouts, and mutations are blocked.",
  AccountClosed: "Sub-account has been permanently closed.",
  NonZeroBalance: "Sub-account still holds a positive balance in at least one token.",
  InvalidLabel: "Label must be 1..=64 printable ASCII bytes without leading or trailing spaces.",
  NotAuthorized: "Caller is neither the sub-account owner nor its delegated operator.",
  InvalidOperator: "Sub-account owner cannot appoint itself as its own delegated operator.",
  OwnerAccountLimit: "Owner has reached the maximum number of indexed sub-accounts (256).",
  InvalidPageLimit: "Directory page limit must be between 1 and 50.",
  SelfTransfer: "Source and destination cannot be identical.",
  EmptyBatch: "Batch operation requires at least one item.",
  BatchTooLarge: "Batch operation exceeds MAX_BATCH_SIZE (32 items).",
  ArithmeticOverflow: "Batch amount summation overflowed signed 128-bit integer range.",
  TokenNotAllowed: "Token deposits are disabled by explicit denylist or active allowlist mode.",
  DepositBelowMinimum: "Deposit amount is below the token's configured minimum.",
  DepositAboveMaximum: "Deposit amount exceeds the token's configured maximum.",
  InvalidTokenConfig: "Token policy bounds must be non-negative with min_deposit <= max_deposit.",
  PayoutDestinationNotAllowed:
    "Outbound destination (address + muxed id) is not registered on the sub-account payout allowlist.",
  DuplicatePayoutDestination:
    "Outbound destination (address + muxed id) is already registered on the sub-account payout allowlist.",
  PayoutDestinationNotFound:
    "Outbound destination (address + muxed id) was not found on the sub-account payout allowlist.",
  PayoutDestinationLimit:
    "Sub-account payout allowlist has reached MAX_PAYOUT_DESTINATIONS (32 entries).",
  OperatorSpendLimitExceeded:
    "Delegated operator operation exceeds the owner-configured per-operation token spend cap.",
  InvalidSpendLimit: "Operator spend and sweep limits must be non-negative (0 disables the cap).",
  DuplicateAttributionRef:
    "External transfer reference has already been attributed or appears twice in the same batch.",
  ZeroAttributionRef: "External attribution reference cannot be 32 zero bytes.",
  TrackedTokenLimit: "Tracked token directory has reached MAX_TRACKED_TOKENS (64 tokens).",
  InvalidSplitRule: "Split weights, recipient uniqueness, or fee ceiling are invalid.",
  SplitRuleMissing: "No split rule is configured for the source account.",
  SweepLimitExceeded: "Recovery exceeds the configured per-operation sweep ceiling.",
  InvalidOutflowBudget:
    "Outflow budget needs a window of 1..=MAX_OUTFLOW_WINDOW_LEDGERS ledgers and a non-negative cap.",
  OutflowBudgetExceeded:
    "Payout would push the sub-account past its rolling-window outflow budget for this token.",
};

const ERROR_BY_CODE: ReadonlyMap<number, TreasuryErrorInfo> = new Map(
  (Object.keys(TreasuryErrorCode) as TreasuryErrorName[]).map((name) => {
    const code = TreasuryErrorCode[name];
    return [code, { code, name, description: ERROR_DESCRIPTIONS[name] }];
  }),
);

/** Looks up structured metadata for a numeric contract error code. */
export function describeTreasuryError(code: number): TreasuryErrorInfo | undefined {
  return ERROR_BY_CODE.get(code);
}

const CONTRACT_ERROR_PATTERN = /Error\(\s*Contract\s*,\s*#(\d+)\s*\)/;

/**
 * Extracts a typed `TreasuryErrorInfo` from a Soroban simulation or RPC host
 * diagnostic string such as `"HostError: Error(Contract, #12)"`.
 */
export function parseContractErrorCode(diagnostic: string): TreasuryErrorInfo | undefined {
  const match = CONTRACT_ERROR_PATTERN.exec(diagnostic);
  if (!match || match[1] === undefined) return undefined;
  const parsed = Number(match[1]);
  if (!Number.isSafeInteger(parsed)) return undefined;
  return describeTreasuryError(parsed);
}

export type AccountStatusName = "Active" | "Frozen" | "Closed";

export const AccountStatusCode = {
  Active: 0,
  Frozen: 1,
  Closed: 2,
} as const satisfies Record<AccountStatusName, number>;

export interface AccountRecord {
  readonly id: bigint;
  readonly owner: string;
  readonly operator?: string;
  readonly label?: string;
  readonly status: AccountStatusName;
  readonly payoutAllowlistEnabled: boolean;
  readonly activeTokenCount: number;
  readonly openedAtLedger: number;
}

export interface PayoutTargetRecord {
  readonly address: string;
  readonly muxedId?: bigint;
}

export interface TokenConfigRecord {
  readonly allowed: boolean;
  readonly minDeposit: bigint;
  readonly maxDeposit: bigint;
}

export interface AttributionItemInput {
  readonly accountId: bigint;
  readonly amount: bigint;
}

export interface MuxedDepositInput {
  readonly to: string;
  readonly amount: bigint;
}

export interface RefAttributionItemInput {
  readonly externalRef: Uint8Array;
  readonly accountId: bigint;
  readonly amount: bigint;
}

export interface AttributionReceiptRecord {
  readonly accountId: bigint;
  readonly token: string;
  readonly amount: bigint;
  readonly attributedAtLedger: number;
}

export interface TokenSnapshotRecord {
  readonly token: string;
  readonly held: bigint;
  readonly liability: bigint;
  readonly unattributed: bigint;
  readonly allowed: boolean;
  readonly minDeposit: bigint;
  readonly maxDeposit: bigint;
}

export interface PayoutInput {
  readonly to: string;
  readonly amount: bigint;
}

export interface TreasuryEventSpec {
  /** Snake-case symbol emitted at topic[0] by Soroban `#[contractevent]`. */
  readonly topic0: string;
  /** Rust struct identifier in `contracts/treasury/src/events.rs`. */
  readonly rustStruct: string;
  /** Additional indexed `#[topic]` fields after `topic0` (topic[1..]). */
  readonly indexedTopics: readonly string[];
  /** Non-topic map fields serialized into the event data payload. */
  readonly dataFields: readonly string[];
}

/**
 * Canonical catalog of `#[contractevent]` definitions emitted by `Treasury`.
 * Topic[0] is always the snake_case symbol derived from `rustStruct`.
 */
export const TREASURY_EVENTS = {
  account_opened: {
    topic0: "account_opened",
    rustStruct: "AccountOpened",
    indexedTopics: ["account_id"],
    dataFields: ["owner"],
  },
  account_transferred: {
    topic0: "account_transferred",
    rustStruct: "AccountTransferred",
    indexedTopics: ["account_id"],
    dataFields: ["previous_owner", "new_owner"],
  },
  account_label_updated: {
    topic0: "account_label_updated",
    rustStruct: "AccountLabelUpdated",
    indexedTopics: ["account_id"],
    dataFields: ["label"],
  },
  operator_updated: {
    topic0: "operator_updated",
    rustStruct: "OperatorUpdated",
    indexedTopics: ["account_id"],
    dataFields: ["operator"],
  },
  account_status_changed: {
    topic0: "account_status_changed",
    rustStruct: "AccountStatusChanged",
    indexedTopics: ["account_id"],
    dataFields: ["status", "actor"],
  },
  deposited: {
    topic0: "deposited",
    rustStruct: "Deposited",
    indexedTopics: ["account_id", "token"],
    dataFields: ["from", "amount", "balance"],
  },
  withdrawn: {
    topic0: "withdrawn",
    rustStruct: "Withdrawn",
    indexedTopics: ["account_id", "token"],
    dataFields: ["to", "to_muxed_id", "amount", "balance"],
  },
  internal_transferred: {
    topic0: "internal_transferred",
    rustStruct: "InternalTransferred",
    indexedTopics: ["from_account_id", "to_account_id", "token"],
    dataFields: ["caller", "amount", "from_balance", "to_balance"],
  },
  attributed: {
    topic0: "attributed",
    rustStruct: "Attributed",
    indexedTopics: ["account_id", "token"],
    dataFields: ["amount", "balance"],
  },
  unattributed_swept: {
    topic0: "unattributed_swept",
    rustStruct: "UnattributedSwept",
    indexedTopics: ["token"],
    dataFields: ["to", "to_muxed_id", "amount", "remaining_unattributed", "admin"],
  },
  allowlist_mode_changed: {
    topic0: "allowlist_mode_changed",
    rustStruct: "AllowlistModeChanged",
    indexedTopics: [],
    dataFields: ["enabled", "admin"],
  },
  token_configured: {
    topic0: "token_configured",
    rustStruct: "TokenConfigured",
    indexedTopics: ["token"],
    dataFields: ["allowed", "min_deposit", "max_deposit", "admin"],
  },
  token_config_removed: {
    topic0: "token_config_removed",
    rustStruct: "TokenConfigRemoved",
    indexedTopics: ["token"],
    dataFields: ["admin"],
  },
  pause_changed: {
    topic0: "pause_changed",
    rustStruct: "PauseChanged",
    indexedTopics: [],
    dataFields: ["paused", "admin"],
  },
  admin_proposed: {
    topic0: "admin_proposed",
    rustStruct: "AdminProposed",
    indexedTopics: [],
    dataFields: ["admin", "proposed"],
  },
  admin_changed: {
    topic0: "admin_changed",
    rustStruct: "AdminChanged",
    indexedTopics: [],
    dataFields: ["previous", "current"],
  },
  payout_allowlist_mode_changed: {
    topic0: "payout_allowlist_mode_changed",
    rustStruct: "PayoutAllowlistModeChanged",
    indexedTopics: ["account_id"],
    dataFields: ["enabled"],
  },
  payout_destination_added: {
    topic0: "payout_destination_added",
    rustStruct: "PayoutDestinationAdded",
    indexedTopics: ["account_id"],
    dataFields: ["address", "muxed_id"],
  },
  payout_destination_removed: {
    topic0: "payout_destination_removed",
    rustStruct: "PayoutDestinationRemoved",
    indexedTopics: ["account_id"],
    dataFields: ["address", "muxed_id"],
  },
  payout_destinations_cleared: {
    topic0: "payout_destinations_cleared",
    rustStruct: "PayoutDestinationsCleared",
    indexedTopics: ["account_id"],
    dataFields: ["removed_count"],
  },
  operator_spend_limit_updated: {
    topic0: "operator_spend_limit_updated",
    rustStruct: "OperatorSpendLimitUpdated",
    indexedTopics: ["account_id", "token"],
    dataFields: ["max_per_op"],
  },
  outflow_budget_updated: {
    topic0: "outflow_budget_updated",
    rustStruct: "OutflowBudgetUpdated",
    indexedTopics: ["account_id", "token"],
    dataFields: ["window_ledgers", "max_amount"],
  },
  attributed_with_ref: {
    topic0: "attributed_with_ref",
    rustStruct: "AttributedWithRef",
    indexedTopics: ["external_ref", "account_id", "token"],
    dataFields: ["amount", "balance"],
  },
  split_rule_updated: {
    topic0: "split_rule_updated",
    rustStruct: "SplitRuleUpdated",
    indexedTopics: ["account_id"],
    dataFields: ["enabled"],
  },
  sweep_limit_updated: {
    topic0: "sweep_limit_updated",
    rustStruct: "SweepLimitUpdated",
    indexedTopics: ["token"],
    dataFields: ["max_per_op", "admin"],
  },
} as const satisfies Record<string, TreasuryEventSpec>;

export type TreasuryEventName = keyof typeof TREASURY_EVENTS;

export type LabelValidationResult =
  | { readonly valid: true }
  | { readonly valid: false; readonly reason: string };

/**
 * Mirrors `storage::validate_label` in `contracts/treasury/src/storage.rs` so
 * clients can reject malformed labels before building a Soroban transaction.
 */
export function validateAccountLabel(label: string): LabelValidationResult {
  const bytes = new TextEncoder().encode(label);
  if (bytes.length === 0) {
    return { valid: false, reason: "label must not be empty" };
  }
  if (bytes.length > MAX_LABEL_LEN) {
    return {
      valid: false,
      reason: `label exceeds ${MAX_LABEL_LEN} bytes (got ${bytes.length})`,
    };
  }
  if (bytes[0] === 0x20 || bytes[bytes.length - 1] === 0x20) {
    return { valid: false, reason: "label must not have leading or trailing spaces" };
  }
  for (let i = 0; i < bytes.length; i++) {
    const b = bytes[i]!;
    if (b < 0x20 || b > 0x7e) {
      return {
        valid: false,
        reason: `label contains non-printable or non-ASCII byte 0x${b.toString(16)} at byte ${i}`,
      };
    }
  }
  return { valid: true };
}

export function assertValidAccountLabel(label: string): void {
  const res = validateAccountLabel(label);
  if (!res.valid) {
    throw new RangeError(`InvalidLabel (#${TreasuryErrorCode.InvalidLabel}): ${res.reason}`);
  }
}
