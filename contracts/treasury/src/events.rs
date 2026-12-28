use soroban_sdk::{contractevent, Address, BytesN, String};

use crate::types::AccountStatus;

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AccountOpened {
    #[topic]
    pub account_id: u64,
    pub owner: Address,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AccountTransferred {
    #[topic]
    pub account_id: u64,
    pub previous_owner: Address,
    pub new_owner: Address,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AccountLabelUpdated {
    #[topic]
    pub account_id: u64,
    pub label: Option<String>,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OperatorUpdated {
    #[topic]
    pub account_id: u64,
    pub operator: Option<Address>,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AccountStatusChanged {
    #[topic]
    pub account_id: u64,
    pub status: AccountStatus,
    pub actor: Address,
}

/// A deposit credited to a sub-account. `account_id` is the CAP-0084 routing
/// id taken from the `W...` destination.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Deposited {
    #[topic]
    pub account_id: u64,
    #[topic]
    pub token: Address,
    pub from: Address,
    pub amount: i128,
    pub balance: i128,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Withdrawn {
    #[topic]
    pub account_id: u64,
    #[topic]
    pub token: Address,
    pub to: Address,
    pub to_muxed_id: Option<u64>,
    pub amount: i128,
    pub balance: i128,
}

/// Funds that arrived without going through `deposit` (a direct SEP-41
/// transfer to the `W...`) were credited to a sub-account by the admin.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Attributed {
    #[topic]
    pub account_id: u64,
    #[topic]
    pub token: Address,
    pub amount: i128,
    pub balance: i128,
}

/// Zero-external-call settlement between two sub-accounts of this treasury.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InternalTransferred {
    #[topic]
    pub from_account_id: u64,
    #[topic]
    pub to_account_id: u64,
    #[topic]
    pub token: Address,
    pub caller: Address,
    pub amount: i128,
    pub from_balance: i128,
    pub to_balance: i128,
}

/// Misrouted or plain-transfer funds not owed to any sub-account were refunded
/// or swept out of the unattributed pool by the admin.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UnattributedSwept {
    #[topic]
    pub token: Address,
    pub to: Address,
    pub to_muxed_id: Option<u64>,
    pub amount: i128,
    pub remaining_unattributed: i128,
    pub admin: Address,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AllowlistModeChanged {
    pub enabled: bool,
    pub admin: Address,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TokenConfigured {
    #[topic]
    pub token: Address,
    pub allowed: bool,
    pub min_deposit: i128,
    pub max_deposit: i128,
    pub admin: Address,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TokenConfigRemoved {
    #[topic]
    pub token: Address,
    pub admin: Address,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PauseChanged {
    pub paused: bool,
    pub admin: Address,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminProposed {
    pub admin: Address,
    pub proposed: Address,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminChanged {
    pub previous: Address,
    pub current: Address,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PayoutAllowlistModeChanged {
    #[topic]
    pub account_id: u64,
    pub enabled: bool,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PayoutDestinationAdded {
    #[topic]
    pub account_id: u64,
    pub address: Address,
    pub muxed_id: Option<u64>,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PayoutDestinationRemoved {
    #[topic]
    pub account_id: u64,
    pub address: Address,
    pub muxed_id: Option<u64>,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PayoutDestinationsCleared {
    #[topic]
    pub account_id: u64,
    pub removed_count: u32,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OperatorSpendLimitUpdated {
    #[topic]
    pub account_id: u64,
    #[topic]
    pub token: Address,
    pub max_per_op: i128,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OutflowBudgetUpdated {
    #[topic]
    pub account_id: u64,
    #[topic]
    pub token: Address,
    pub window_ledgers: u32,
    pub max_amount: i128,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AttributedWithRef {
    #[topic]
    pub external_ref: BytesN<32>,
    #[topic]
    pub account_id: u64,
    #[topic]
    pub token: Address,
    pub amount: i128,
    pub balance: i128,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SplitRuleUpdated {
    #[topic]
    pub account_id: u64,
    pub enabled: bool,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SweepLimitUpdated {
    #[topic]
    pub token: Address,
    pub max_per_op: i128,
    pub admin: Address,
}
