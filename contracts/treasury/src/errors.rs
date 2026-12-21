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
}
