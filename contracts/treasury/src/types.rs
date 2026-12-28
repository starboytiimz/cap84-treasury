use soroban_sdk::{contracttype, Address, BytesN, MuxedAddress, String};

/// Storage keys. `Admin`, `PendingAdmin`, `Paused` and `NextAccountId` live in
/// instance storage; the rest live in persistent storage and are TTL-bumped on
/// every touch.
///
/// A muxed address is deliberately never used as a key (the SDK forbids it):
/// sub-accounts are keyed by the plain `u64` id extracted from the `W...`.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DataKey {
    Admin,
    PendingAdmin,
    Paused,
    AllowlistEnabled,
    NextAccountId,
    Account(u64),
    OwnerAccounts(Address),
    Balance(u64, Address),
    Liability(Address),
    TokenConfig(Address),
    PayoutDestinations(u64),
    OperatorSpendLimit(u64, Address),
    AttributionReceipt(BytesN<32>),
    TrackedTokens,
    SplitRule(u64),
    SweepLimit(Address),
    OutflowBudget(u64, Address),
    OutflowUsage(u64, Address),
}

/// A destination and its share of the gross settlement, in basis points.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SplitShare {
    pub account_id: u64,
    pub basis_points: u32,
}

/// Owner-configured internal settlement rule. Shares and optional fee sum to 10,000.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SplitRule {
    pub shares: soroban_sdk::Vec<SplitShare>,
    pub fee_account_id: Option<u64>,
    pub fee_basis_points: u32,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SplitAllocation {
    pub account_id: u64,
    pub amount: i128,
}

/// Lifecycle state of a registered sub-account.
#[contracttype]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum AccountStatus {
    /// Normal operation: accepts deposits, attributions and withdrawals.
    Active = 0,
    /// Isolated by admin: blocks deposits, withdrawals and owner mutations,
    /// while still permitting admin attribution of already-landed transfers.
    Frozen = 1,
    /// Retired by owner when all token balances are zero. Terminal state.
    Closed = 2,
}

/// A registered sub-account: the party (and optional delegated hot operator)
/// that may withdraw funds credited to a routing id.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Account {
    pub owner: Address,
    pub operator: Option<Address>,
    pub label: Option<String>,
    pub status: AccountStatus,
    pub payout_allowlist_enabled: bool,
    pub active_token_count: u32,
    pub opened_at_ledger: u32,
}

/// Normalized outbound beneficiary entry on a sub-account's payout allowlist.
/// Decomposing `MuxedAddress` into `(address, muxed_id)` keeps persistent
/// storage compatible with Soroban's key/value constraints while pinning the
/// exact SEP-23 `M...` or CAP-0084 `W...` memo id against memo-swap attacks.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PayoutTarget {
    pub address: Address,
    pub muxed_id: Option<u64>,
}

impl PayoutTarget {
    pub fn from_muxed(dest: &MuxedAddress) -> Self {
        Self {
            address: dest.address(),
            muxed_id: dest.id(),
        }
    }
}

/// Pair of routing id and account metadata returned by paginated directory queries.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AccountEntry {
    pub id: u64,
    pub account: Account,
}

/// One credit entry inside an `attribute_batch` call.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AttributionItem {
    pub account_id: u64,
    pub amount: i128,
}

/// One outbound leg inside a `withdraw_batch` call. `to` may be a plain
/// `G...`/`C...` address or a muxed `M...`/`W...` destination whose memo id is
/// forwarded to the SEP-41 token contract.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Payout {
    pub to: MuxedAddress,
    pub amount: i128,
}

/// Deposit admission rules for a specific SEP-41 token contract.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TokenConfig {
    /// Whether interactive `deposit` calls are permitted for this token.
    pub allowed: bool,
    /// Minimum single deposit (`0` disables the floor beyond `> 0`).
    pub min_deposit: i128,
    /// Maximum single deposit (`0` means uncapped).
    pub max_deposit: i128,
}

/// One inbound CAP-0084 `W...` deposit leg inside a `deposit_batch` call.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MuxedDeposit {
    pub to: MuxedAddress,
    pub amount: i128,
}

/// One replay-protected credit entry inside an `attribute_batch_with_ref` call.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RefAttributionItem {
    pub external_ref: BytesN<32>,
    pub account_id: u64,
    pub amount: i128,
}

/// Immutable on-chain receipt linking an off-chain SEP-41 `W...` transfer
/// reference (`BytesN<32>`) to its reconciled sub-account credit.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AttributionReceipt {
    pub account_id: u64,
    pub token: Address,
    pub amount: i128,
    pub attributed_at_ledger: u32,
}

/// Consolidated solvency and deposit-policy snapshot for a SEP-41 token.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TokenSnapshot {
    pub token: Address,
    pub held: i128,
    pub liability: i128,
    pub unattributed: i128,
    pub allowed: bool,
    pub min_deposit: i128,
    pub max_deposit: i128,
}

/// Owner-configured ceiling on external payouts of one token from one
/// sub-account within a fixed window measured in ledgers.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OutflowBudget {
    pub window_ledgers: u32,
    pub max_amount: i128,
}

/// Running outflow inside the current budget window. The window opens at the
/// first payout after the previous one lapsed.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OutflowUsage {
    pub window_start: u32,
    pub spent: i128,
}
