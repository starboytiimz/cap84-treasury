use soroban_sdk::{contractevent, Address};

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
