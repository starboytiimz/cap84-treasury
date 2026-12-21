use soroban_sdk::{Address, Env};

use crate::errors::Error;
use crate::types::{Account, DataKey};

const DAY_IN_LEDGERS: u32 = 17_280;
const INSTANCE_BUMP: u32 = 60 * DAY_IN_LEDGERS;
const INSTANCE_THRESHOLD: u32 = INSTANCE_BUMP - 30 * DAY_IN_LEDGERS;
const PERSISTENT_BUMP: u32 = 180 * DAY_IN_LEDGERS;
const PERSISTENT_THRESHOLD: u32 = PERSISTENT_BUMP - 30 * DAY_IN_LEDGERS;

/// First id handed out by `open_account`. Id `0` is reserved so that a
/// zero-initialised memo from an off-chain system can never match an account.
pub const FIRST_ACCOUNT_ID: u64 = 1;

pub fn extend_instance(env: &Env) {
    env.storage()
        .instance()
        .extend_ttl(INSTANCE_THRESHOLD, INSTANCE_BUMP);
}

fn extend_persistent(env: &Env, key: &DataKey) {
    env.storage()
        .persistent()
        .extend_ttl(key, PERSISTENT_THRESHOLD, PERSISTENT_BUMP);
}

// --- admin / pause ---------------------------------------------------------

pub fn admin(env: &Env) -> Address {
    env.storage()
        .instance()
        .get(&DataKey::Admin)
        .expect("treasury not initialised")
}

pub fn set_admin(env: &Env, admin: &Address) {
    env.storage().instance().set(&DataKey::Admin, admin);
}

pub fn pending_admin(env: &Env) -> Option<Address> {
    env.storage().instance().get(&DataKey::PendingAdmin)
}

pub fn set_pending_admin(env: &Env, pending: &Address) {
    env.storage()
        .instance()
        .set(&DataKey::PendingAdmin, pending);
}

pub fn clear_pending_admin(env: &Env) {
    env.storage().instance().remove(&DataKey::PendingAdmin);
}

pub fn is_paused(env: &Env) -> bool {
    env.storage()
        .instance()
        .get(&DataKey::Paused)
        .unwrap_or(false)
}

pub fn set_paused(env: &Env, paused: bool) {
    env.storage().instance().set(&DataKey::Paused, &paused);
}

pub fn require_not_paused(env: &Env) -> Result<(), Error> {
    if is_paused(env) {
        Err(Error::Paused)
    } else {
        Ok(())
    }
}

// --- sub-account registry --------------------------------------------------

pub fn next_account_id(env: &Env) -> u64 {
    env.storage()
        .instance()
        .get(&DataKey::NextAccountId)
        .unwrap_or(FIRST_ACCOUNT_ID)
}

/// Reserves and returns the next sequential id.
pub fn allocate_account_id(env: &Env) -> Result<u64, Error> {
    let id = next_account_id(env);
    let next = id.checked_add(1).ok_or(Error::IdSpaceExhausted)?;
    env.storage().instance().set(&DataKey::NextAccountId, &next);
    Ok(id)
}

pub fn account_count(env: &Env) -> u64 {
    next_account_id(env) - FIRST_ACCOUNT_ID
}

pub fn load_account(env: &Env, id: u64) -> Result<Account, Error> {
    let key = DataKey::Account(id);
    let account: Account = env
        .storage()
        .persistent()
        .get(&key)
        .ok_or(Error::UnknownAccount)?;
    extend_persistent(env, &key);
    Ok(account)
}

pub fn save_account(env: &Env, id: u64, account: &Account) {
    let key = DataKey::Account(id);
    env.storage().persistent().set(&key, account);
    extend_persistent(env, &key);
}

// --- ledger ----------------------------------------------------------------

pub fn balance(env: &Env, id: u64, token: &Address) -> i128 {
    let key = DataKey::Balance(id, token.clone());
    let value: Option<i128> = env.storage().persistent().get(&key);
    match value {
        Some(v) => {
            extend_persistent(env, &key);
            v
        }
        None => 0,
    }
}

pub fn liability(env: &Env, token: &Address) -> i128 {
    let key = DataKey::Liability(token.clone());
    let value: Option<i128> = env.storage().persistent().get(&key);
    match value {
        Some(v) => {
            extend_persistent(env, &key);
            v
        }
        None => 0,
    }
}

/// Credits `amount` to a sub-account and to the per-token liability total.
/// Returns the sub-account's new balance.
pub fn credit(env: &Env, id: u64, token: &Address, amount: i128) -> i128 {
    let new_balance = balance(env, id, token)
        .checked_add(amount)
        .expect("balance overflow");
    let new_liability = liability(env, token)
        .checked_add(amount)
        .expect("liability overflow");
    write_ledger(env, id, token, new_balance, new_liability);
    new_balance
}

/// Debits `amount` from a sub-account and the liability total. Returns the
/// sub-account's new balance.
pub fn debit(env: &Env, id: u64, token: &Address, amount: i128) -> Result<i128, Error> {
    let current = balance(env, id, token);
    let new_balance = current
        .checked_sub(amount)
        .filter(|b| *b >= 0)
        .ok_or(Error::InsufficientBalance)?;
    // The liability total is the sum of all balances, so it cannot underflow
    // while the per-account invariant holds.
    let new_liability = liability(env, token) - amount;
    write_ledger(env, id, token, new_balance, new_liability);
    Ok(new_balance)
}

fn write_ledger(env: &Env, id: u64, token: &Address, new_balance: i128, new_liability: i128) {
    let balance_key = DataKey::Balance(id, token.clone());
    env.storage().persistent().set(&balance_key, &new_balance);
    extend_persistent(env, &balance_key);
    let liability_key = DataKey::Liability(token.clone());
    env.storage()
        .persistent()
        .set(&liability_key, &new_liability);
    extend_persistent(env, &liability_key);
}
