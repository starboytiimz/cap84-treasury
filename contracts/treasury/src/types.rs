use soroban_sdk::{contracttype, Address};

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
    NextAccountId,
    Account(u64),
    Balance(u64, Address),
    Liability(Address),
}

/// A registered sub-account: the party that may withdraw funds credited to a
/// routing id.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Account {
    pub owner: Address,
    pub opened_at_ledger: u32,
}
