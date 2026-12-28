use soroban_sdk::contracterror;

/// Errors returned by the treasury. Codes are part of the public ABI and
/// mirrored by `@cap84-treasury/sdk`; never renumber an existing variant.
#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum Error {
    /// The destination is a plain `G...`/`C...` address, so it carries no routing id.
    NotMuxed = 1,
    /// The destination's address part is a different contract than this treasury.
    WrongTreasury = 2,
    /// The routing id is not registered in the sub-account registry.
    UnknownAccount = 3,
    /// Amounts must be strictly positive.
    InvalidAmount = 4,
    /// The sub-account ledger does not hold enough of the token.
    InsufficientBalance = 5,
    /// The treasury is paused by its admin.
    Paused = 6,
    /// No admin transfer is pending, or the caller is not the proposed admin.
    NotPendingAdmin = 7,
    /// The token credited the treasury with a different amount than requested
    /// (fee-on-transfer or otherwise non-conforming token).
    TransferMismatch = 8,
    /// Attribution asked for more than the unattributed token balance.
    InsufficientUnattributed = 9,
    /// The sequential sub-account id space is exhausted.
    IdSpaceExhausted = 10,
    /// The owner of a sub-account cannot be re-assigned to itself.
    SameOwner = 11,
    /// The sub-account has been frozen by the admin.
    AccountFrozen = 12,
    /// The sub-account has been permanently closed.
    AccountClosed = 13,
    /// A sub-account with remaining token balances cannot be closed.
    NonZeroBalance = 14,
    /// A label is empty, whitespace-padded, non-ASCII, or longer than 64 bytes.
    InvalidLabel = 15,
    /// The caller is neither the sub-account owner nor its delegated operator.
    NotAuthorized = 16,
    /// An owner cannot appoint itself as its own delegated operator.
    InvalidOperator = 17,
    /// The owner has reached the per-owner sub-account index cap.
    OwnerAccountLimit = 18,
    /// Page limit must be between 1 and `MAX_PAGE_LIMIT`.
    InvalidPageLimit = 19,
    /// Source and destination sub-accounts cannot be the same id.
    SelfTransfer = 20,
    /// Batch operations require at least one item.
    EmptyBatch = 21,
    /// Batch size exceeds `MAX_BATCH_SIZE`.
    BatchTooLarge = 22,
    /// Sum of amounts overflowed `i128`.
    ArithmeticOverflow = 23,
    /// Deposits of this token are blocked by denylist or missing allowlist entry.
    TokenNotAllowed = 24,
    /// Deposit amount is smaller than the token's configured minimum.
    DepositBelowMinimum = 25,
    /// Deposit amount exceeds the token's configured maximum.
    DepositAboveMaximum = 26,
    /// Token policy has negative bounds or `min_deposit > max_deposit`.
    InvalidTokenConfig = 27,
    /// Outbound destination (address + muxed id) is not on the sub-account's payout allowlist.
    PayoutDestinationNotAllowed = 28,
    /// Outbound destination (address + muxed id) is already present on the payout allowlist.
    DuplicatePayoutDestination = 29,
    /// Outbound destination (address + muxed id) was not found on the payout allowlist.
    PayoutDestinationNotFound = 30,
    /// Sub-account payout allowlist has reached `MAX_PAYOUT_DESTINATIONS`.
    PayoutDestinationLimit = 31,
    /// Delegated operator operation exceeds the owner-configured per-operation token spend cap.
    OperatorSpendLimitExceeded = 32,
    /// Spend and sweep limits cannot be negative (`0` disables the cap).
    InvalidSpendLimit = 33,
    /// The external transfer reference has already been attributed (or is duplicated in a batch).
    DuplicateAttributionRef = 34,
    /// External attribution references cannot be all-zero bytes.
    ZeroAttributionRef = 35,
    /// On-chain tracked token directory has reached `MAX_TRACKED_TOKENS`.
    TrackedTokenLimit = 36,
    /// Split weights, recipient uniqueness or fee ceiling are invalid.
    InvalidSplitRule = 37,
    /// No split rule is configured for the source account.
    SplitRuleMissing = 38,
    /// Recovery exceeds the configured per-operation sweep ceiling.
    SweepLimitExceeded = 39,
    /// Outflow budget needs a window of 1..=`MAX_OUTFLOW_WINDOW_LEDGERS` ledgers and a non-negative cap.
    InvalidOutflowBudget = 40,
    /// The payout would push the sub-account past its rolling-window outflow budget for this token.
    OutflowBudgetExceeded = 41,
}
