use soroban_sdk::{Address, BytesN, Env, MuxedAddress, String, Vec};

use crate::errors::Error;
use crate::types::{
    Account, AccountEntry, AccountStatus, AttributionReceipt, DataKey, OutflowBudget, OutflowUsage,
    PayoutTarget, TokenConfig,
};

const DAY_IN_LEDGERS: u32 = 17_280;
const INSTANCE_BUMP: u32 = 60 * DAY_IN_LEDGERS;
const INSTANCE_THRESHOLD: u32 = INSTANCE_BUMP - 30 * DAY_IN_LEDGERS;
const PERSISTENT_BUMP: u32 = 180 * DAY_IN_LEDGERS;
const PERSISTENT_THRESHOLD: u32 = PERSISTENT_BUMP - 30 * DAY_IN_LEDGERS;

/// First id handed out by `open_account`. Id `0` is reserved so that a
/// zero-initialised memo from an off-chain system can never match an account.
pub const FIRST_ACCOUNT_ID: u64 = 1;

/// Maximum UTF-8 / printable-ASCII byte length for a sub-account label.
pub const MAX_LABEL_LEN: usize = 64;

/// Maximum number of sub-accounts indexed under a single owner address,
/// bounding the persistent XDR entry well below Soroban's 64 KiB ceiling.
pub const MAX_ACCOUNTS_PER_OWNER: u32 = 256;

/// Maximum number of sub-accounts returned in one `accounts_page` query.
pub const MAX_PAGE_LIMIT: u32 = 50;

/// Maximum number of items accepted by `attribute_batch`, `withdraw_batch` and
/// `balances_of` in a single invocation.
pub const MAX_BATCH_SIZE: u32 = 32;

/// Maximum number of outbound `(address, muxed_id)` destinations stored in a
/// single sub-account's payout allowlist.
pub const MAX_PAYOUT_DESTINATIONS: u32 = 32;

/// Maximum number of distinct SEP-41 token contracts indexed in `TrackedTokens`.
pub const MAX_TRACKED_TOKENS: u32 = 64;

pub fn extend_instance(env: &Env) {
    env.storage()
        .instance()
        .extend_ttl(INSTANCE_THRESHOLD, INSTANCE_BUMP);
}

pub(crate) fn extend_persistent(env: &Env, key: &DataKey) {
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

// --- token policy ----------------------------------------------------------

pub fn is_allowlist_enabled(env: &Env) -> bool {
    env.storage()
        .instance()
        .get(&DataKey::AllowlistEnabled)
        .unwrap_or(false)
}

pub fn set_allowlist_enabled(env: &Env, enabled: bool) {
    env.storage()
        .instance()
        .set(&DataKey::AllowlistEnabled, &enabled);
}

pub fn validate_token_config(config: &TokenConfig) -> Result<(), Error> {
    if config.min_deposit < 0 || config.max_deposit < 0 {
        return Err(Error::InvalidTokenConfig);
    }
    if config.max_deposit > 0 && config.min_deposit > config.max_deposit {
        return Err(Error::InvalidTokenConfig);
    }
    Ok(())
}

pub fn token_config(env: &Env, token: &Address) -> Option<TokenConfig> {
    let key = DataKey::TokenConfig(token.clone());
    match env.storage().persistent().get::<_, TokenConfig>(&key) {
        Some(cfg) => {
            extend_persistent(env, &key);
            Some(cfg)
        }
        None => None,
    }
}

pub fn save_token_config(env: &Env, token: &Address, config: &TokenConfig) {
    let key = DataKey::TokenConfig(token.clone());
    env.storage().persistent().set(&key, config);
    extend_persistent(env, &key);
}

pub fn remove_token_config(env: &Env, token: &Address) {
    env.storage()
        .persistent()
        .remove(&DataKey::TokenConfig(token.clone()));
}

pub fn effective_token_policy(env: &Env, token: &Address) -> TokenConfig {
    match token_config(env, token) {
        Some(cfg) => cfg,
        None => TokenConfig {
            allowed: !is_allowlist_enabled(env),
            min_deposit: 0,
            max_deposit: 0,
        },
    }
}

pub fn tracked_tokens(env: &Env) -> Vec<Address> {
    let key = DataKey::TrackedTokens;
    match env.storage().persistent().get::<_, Vec<Address>>(&key) {
        Some(list) => {
            extend_persistent(env, &key);
            list
        }
        None => Vec::new(env),
    }
}

pub fn track_token(env: &Env, token: &Address) -> Result<(), Error> {
    let mut list = tracked_tokens(env);
    for existing in list.iter() {
        if existing == *token {
            return Ok(());
        }
    }
    if list.len() >= MAX_TRACKED_TOKENS {
        return Err(Error::TrackedTokenLimit);
    }
    list.push_back(token.clone());
    let key = DataKey::TrackedTokens;
    env.storage().persistent().set(&key, &list);
    extend_persistent(env, &key);
    Ok(())
}

pub fn check_deposit_policy(env: &Env, token: &Address, amount: i128) -> Result<(), Error> {
    match token_config(env, token) {
        Some(cfg) => {
            if !cfg.allowed {
                return Err(Error::TokenNotAllowed);
            }
            if cfg.min_deposit > 0 && amount < cfg.min_deposit {
                return Err(Error::DepositBelowMinimum);
            }
            if cfg.max_deposit > 0 && amount > cfg.max_deposit {
                return Err(Error::DepositAboveMaximum);
            }
            Ok(())
        }
        None => {
            if is_allowlist_enabled(env) {
                Err(Error::TokenNotAllowed)
            } else {
                Ok(())
            }
        }
    }
}

// --- sub-account registry & validation -------------------------------------

pub fn validate_label(label: &String) -> Result<(), Error> {
    let len = label.len() as usize;
    if len == 0 || len > MAX_LABEL_LEN {
        return Err(Error::InvalidLabel);
    }
    let mut buf = [0u8; MAX_LABEL_LEN];
    label.copy_into_slice(&mut buf[..len]);
    let bytes = &buf[..len];
    if bytes[0] == b' ' || bytes[len - 1] == b' ' {
        return Err(Error::InvalidLabel);
    }
    if !bytes.iter().all(|b| (0x20..=0x7E).contains(b)) {
        return Err(Error::InvalidLabel);
    }
    Ok(())
}

pub fn require_account_active(account: &Account) -> Result<(), Error> {
    match account.status {
        AccountStatus::Active => Ok(()),
        AccountStatus::Frozen => Err(Error::AccountFrozen),
        AccountStatus::Closed => Err(Error::AccountClosed),
    }
}

pub fn require_account_not_closed(account: &Account) -> Result<(), Error> {
    match account.status {
        AccountStatus::Active | AccountStatus::Frozen => Ok(()),
        AccountStatus::Closed => Err(Error::AccountClosed),
    }
}

pub fn require_spender_authorized(account: &Account, caller: &Address) -> Result<(), Error> {
    let allowed =
        *caller == account.owner || account.operator.as_ref().is_some_and(|op| op == caller);
    if !allowed {
        return Err(Error::NotAuthorized);
    }
    caller.require_auth();
    Ok(())
}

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

pub fn owner_accounts(env: &Env, owner: &Address) -> Vec<u64> {
    let key = DataKey::OwnerAccounts(owner.clone());
    match env.storage().persistent().get::<_, Vec<u64>>(&key) {
        Some(list) => {
            extend_persistent(env, &key);
            list
        }
        None => Vec::new(env),
    }
}

pub fn add_owner_account(env: &Env, owner: &Address, id: u64) -> Result<(), Error> {
    let mut list = owner_accounts(env, owner);
    if list.len() >= MAX_ACCOUNTS_PER_OWNER {
        return Err(Error::OwnerAccountLimit);
    }
    list.push_back(id);
    let key = DataKey::OwnerAccounts(owner.clone());
    env.storage().persistent().set(&key, &list);
    extend_persistent(env, &key);
    Ok(())
}

pub fn remove_owner_account(env: &Env, owner: &Address, id: u64) {
    let list = owner_accounts(env, owner);
    let mut updated = Vec::new(env);
    for item in list.iter() {
        if item != id {
            updated.push_back(item);
        }
    }
    let key = DataKey::OwnerAccounts(owner.clone());
    if updated.is_empty() {
        env.storage().persistent().remove(&key);
    } else {
        env.storage().persistent().set(&key, &updated);
        extend_persistent(env, &key);
    }
}

pub fn accounts_page(env: &Env, start_id: u64, limit: u32) -> Result<Vec<AccountEntry>, Error> {
    if limit == 0 || limit > MAX_PAGE_LIMIT {
        return Err(Error::InvalidPageLimit);
    }
    let upper = next_account_id(env);
    let mut cursor = start_id.max(FIRST_ACCOUNT_ID);
    let mut page = Vec::new(env);
    while cursor < upper && page.len() < limit {
        let account = load_account(env, cursor)?;
        page.push_back(AccountEntry {
            id: cursor,
            account,
        });
        cursor += 1;
    }
    Ok(page)
}

// --- outbound payout allowlist & operator spend caps -----------------------

pub fn payout_destinations(env: &Env, id: u64) -> Vec<PayoutTarget> {
    let key = DataKey::PayoutDestinations(id);
    match env.storage().persistent().get::<_, Vec<PayoutTarget>>(&key) {
        Some(list) => {
            extend_persistent(env, &key);
            list
        }
        None => Vec::new(env),
    }
}

pub fn validate_payout_destination(
    env: &Env,
    source_id: u64,
    destination: &MuxedAddress,
) -> Result<PayoutTarget, Error> {
    let target = PayoutTarget::from_muxed(destination);
    if target.address == env.current_contract_address() {
        match target.muxed_id {
            None => return Err(Error::NotMuxed),
            Some(0) => return Err(Error::UnknownAccount),
            Some(dest_id) if dest_id == source_id => return Err(Error::SelfTransfer),
            Some(_) => {}
        }
    }
    Ok(target)
}

pub fn add_payout_destination(
    env: &Env,
    id: u64,
    destination: &MuxedAddress,
) -> Result<(PayoutTarget, u32), Error> {
    let target = validate_payout_destination(env, id, destination)?;
    let mut list = payout_destinations(env, id);
    for existing in list.iter() {
        if existing == target {
            return Err(Error::DuplicatePayoutDestination);
        }
    }
    if list.len() >= MAX_PAYOUT_DESTINATIONS {
        return Err(Error::PayoutDestinationLimit);
    }
    list.push_back(target.clone());
    let len = list.len();
    let key = DataKey::PayoutDestinations(id);
    env.storage().persistent().set(&key, &list);
    extend_persistent(env, &key);
    Ok((target, len))
}

pub fn remove_payout_destination(
    env: &Env,
    id: u64,
    destination: &MuxedAddress,
) -> Result<(PayoutTarget, u32), Error> {
    let target = PayoutTarget::from_muxed(destination);
    let list = payout_destinations(env, id);
    let mut updated = Vec::new(env);
    let mut found = false;
    for existing in list.iter() {
        if existing == target {
            found = true;
        } else {
            updated.push_back(existing);
        }
    }
    if !found {
        return Err(Error::PayoutDestinationNotFound);
    }
    let remaining = updated.len();
    let key = DataKey::PayoutDestinations(id);
    if updated.is_empty() {
        env.storage().persistent().remove(&key);
    } else {
        env.storage().persistent().set(&key, &updated);
        extend_persistent(env, &key);
    }
    Ok((target, remaining))
}

pub fn clear_payout_destinations(env: &Env, id: u64) -> u32 {
    let key = DataKey::PayoutDestinations(id);
    match env.storage().persistent().get::<_, Vec<PayoutTarget>>(&key) {
        Some(list) => {
            let removed = list.len();
            env.storage().persistent().remove(&key);
            removed
        }
        None => 0,
    }
}

pub fn is_payout_destination_allowed(
    env: &Env,
    id: u64,
    account: &Account,
    destination: &MuxedAddress,
) -> bool {
    is_payout_target_allowed(env, id, account, &PayoutTarget::from_muxed(destination))
}

pub fn is_payout_target_allowed(
    env: &Env,
    id: u64,
    account: &Account,
    target: &PayoutTarget,
) -> bool {
    if !account.payout_allowlist_enabled {
        return true;
    }
    let list = payout_destinations(env, id);
    for existing in list.iter() {
        if &existing == target {
            return true;
        }
    }
    false
}

pub fn check_payout_allowed(
    env: &Env,
    id: u64,
    account: &Account,
    destination: &MuxedAddress,
) -> Result<(), Error> {
    if is_payout_destination_allowed(env, id, account, destination) {
        Ok(())
    } else {
        Err(Error::PayoutDestinationNotAllowed)
    }
}

pub fn operator_spend_limit(env: &Env, id: u64, token: &Address) -> i128 {
    let key = DataKey::OperatorSpendLimit(id, token.clone());
    match env.storage().persistent().get::<_, i128>(&key) {
        Some(limit) => {
            extend_persistent(env, &key);
            limit
        }
        None => 0,
    }
}

pub fn set_operator_spend_limit(
    env: &Env,
    id: u64,
    token: &Address,
    max_per_op: i128,
) -> Result<(), Error> {
    if max_per_op < 0 {
        return Err(Error::InvalidSpendLimit);
    }
    let key = DataKey::OperatorSpendLimit(id, token.clone());
    if max_per_op == 0 {
        env.storage().persistent().remove(&key);
    } else {
        env.storage().persistent().set(&key, &max_per_op);
        extend_persistent(env, &key);
    }
    Ok(())
}

pub fn check_operator_spend_limit(
    env: &Env,
    id: u64,
    account: &Account,
    caller: &Address,
    token: &Address,
    amount: i128,
) -> Result<(), Error> {
    if *caller == account.owner {
        return Ok(());
    }
    let limit = operator_spend_limit(env, id, token);
    if limit > 0 && amount > limit {
        Err(Error::OperatorSpendLimitExceeded)
    } else {
        Ok(())
    }
}

// --- rolling outflow budgets -----------------------------------------------

/// Longest budget window an owner may configure (30 days of ledgers).
pub const MAX_OUTFLOW_WINDOW_LEDGERS: u32 = 30 * DAY_IN_LEDGERS;

pub fn outflow_budget(env: &Env, id: u64, token: &Address) -> Option<OutflowBudget> {
    let key = DataKey::OutflowBudget(id, token.clone());
    let budget = env.storage().persistent().get::<_, OutflowBudget>(&key);
    if budget.is_some() {
        extend_persistent(env, &key);
    }
    budget
}

/// Installs, replaces or (when `max_amount == 0`) clears the budget. Any
/// previously accumulated usage is discarded so a new policy starts clean.
pub fn set_outflow_budget(
    env: &Env,
    id: u64,
    token: &Address,
    window_ledgers: u32,
    max_amount: i128,
) -> Result<(), Error> {
    let budget_key = DataKey::OutflowBudget(id, token.clone());
    let usage_key = DataKey::OutflowUsage(id, token.clone());
    if max_amount < 0 {
        return Err(Error::InvalidOutflowBudget);
    }
    env.storage().persistent().remove(&usage_key);
    if max_amount == 0 {
        env.storage().persistent().remove(&budget_key);
        return Ok(());
    }
    if window_ledgers == 0 || window_ledgers > MAX_OUTFLOW_WINDOW_LEDGERS {
        return Err(Error::InvalidOutflowBudget);
    }
    env.storage().persistent().set(
        &budget_key,
        &OutflowBudget {
            window_ledgers,
            max_amount,
        },
    );
    extend_persistent(env, &budget_key);
    Ok(())
}

/// Amount already paid out in the live window; zero once the window lapsed.
fn live_outflow(env: &Env, id: u64, token: &Address, budget: &OutflowBudget) -> OutflowUsage {
    let now = env.ledger().sequence();
    let key = DataKey::OutflowUsage(id, token.clone());
    match env.storage().persistent().get::<_, OutflowUsage>(&key) {
        Some(usage) if now.saturating_sub(usage.window_start) < budget.window_ledgers => usage,
        _ => OutflowUsage {
            window_start: now,
            spent: 0,
        },
    }
}

/// Remaining allowance in the live window, or `None` when no budget is set.
pub fn outflow_remaining(env: &Env, id: u64, token: &Address) -> Option<i128> {
    let budget = outflow_budget(env, id, token)?;
    let usage = live_outflow(env, id, token, &budget);
    Some(budget.max_amount - usage.spent)
}

/// Records `amount` against the budget, rejecting payouts beyond the cap.
/// A no-op for token/account pairs without a budget.
pub fn consume_outflow(env: &Env, id: u64, token: &Address, amount: i128) -> Result<(), Error> {
    let Some(budget) = outflow_budget(env, id, token) else {
        return Ok(());
    };
    let mut usage = live_outflow(env, id, token, &budget);
    usage.spent = usage
        .spent
        .checked_add(amount)
        .filter(|spent| *spent <= budget.max_amount)
        .ok_or(Error::OutflowBudgetExceeded)?;
    let key = DataKey::OutflowUsage(id, token.clone());
    env.storage().persistent().set(&key, &usage);
    extend_persistent(env, &key);
    Ok(())
}

// --- idempotent attribution receipts ---------------------------------------

pub fn validate_attribution_ref(external_ref: &BytesN<32>) -> Result<(), Error> {
    if external_ref.to_array() == [0u8; 32] {
        Err(Error::ZeroAttributionRef)
    } else {
        Ok(())
    }
}

pub fn has_attribution_receipt(env: &Env, external_ref: &BytesN<32>) -> bool {
    let key = DataKey::AttributionReceipt(external_ref.clone());
    if env.storage().persistent().has(&key) {
        extend_persistent(env, &key);
        true
    } else {
        false
    }
}

pub fn attribution_receipt(env: &Env, external_ref: &BytesN<32>) -> Option<AttributionReceipt> {
    let key = DataKey::AttributionReceipt(external_ref.clone());
    match env
        .storage()
        .persistent()
        .get::<_, AttributionReceipt>(&key)
    {
        Some(receipt) => {
            extend_persistent(env, &key);
            Some(receipt)
        }
        None => None,
    }
}

pub fn save_attribution_receipt(
    env: &Env,
    external_ref: &BytesN<32>,
    receipt: &AttributionReceipt,
) {
    let key = DataKey::AttributionReceipt(external_ref.clone());
    env.storage().persistent().set(&key, receipt);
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
/// Updates `active_token_count` when a token balance transitions from zero.
/// Returns the sub-account's new balance.
pub fn credit(env: &Env, id: u64, token: &Address, amount: i128) -> i128 {
    let previous = balance(env, id, token);
    let new_balance = previous.checked_add(amount).expect("balance overflow");
    let new_liability = liability(env, token)
        .checked_add(amount)
        .expect("liability overflow");
    write_ledger(env, id, token, new_balance, new_liability);
    if previous == 0 && new_balance > 0 {
        let mut account = load_account(env, id).expect("credited account exists");
        account.active_token_count = account
            .active_token_count
            .checked_add(1)
            .expect("active token count overflow");
        save_account(env, id, &account);
    }
    new_balance
}

/// Debits `amount` from a sub-account and the liability total.
/// Updates `active_token_count` when a token balance drains to zero.
/// Returns the sub-account's new balance.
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
    if current > 0 && new_balance == 0 {
        let mut account = load_account(env, id)?;
        account.active_token_count = account
            .active_token_count
            .checked_sub(1)
            .expect("active token count underflow");
        save_account(env, id, &account);
    }
    Ok(new_balance)
}

/// Moves `amount` of `token` directly between two distinct sub-accounts on the
/// internal ledger without touching the external token contract or changing the
/// total liability. Updates `active_token_count` on zero crossings.
pub fn transfer_book(
    env: &Env,
    from_id: u64,
    to_id: u64,
    token: &Address,
    amount: i128,
) -> Result<(i128, i128), Error> {
    let from_prev = balance(env, from_id, token);
    let new_from = from_prev
        .checked_sub(amount)
        .filter(|b| *b >= 0)
        .ok_or(Error::InsufficientBalance)?;
    let to_prev = balance(env, to_id, token);
    let new_to = to_prev
        .checked_add(amount)
        .ok_or(Error::ArithmeticOverflow)?;

    let from_key = DataKey::Balance(from_id, token.clone());
    env.storage().persistent().set(&from_key, &new_from);
    extend_persistent(env, &from_key);

    let to_key = DataKey::Balance(to_id, token.clone());
    env.storage().persistent().set(&to_key, &new_to);
    extend_persistent(env, &to_key);

    let liability_key = DataKey::Liability(token.clone());
    if env.storage().persistent().has(&liability_key) {
        extend_persistent(env, &liability_key);
    }

    if from_prev > 0 && new_from == 0 {
        let mut from_acc = load_account(env, from_id)?;
        from_acc.active_token_count = from_acc
            .active_token_count
            .checked_sub(1)
            .expect("active token count underflow");
        save_account(env, from_id, &from_acc);
    }
    if to_prev == 0 && new_to > 0 {
        let mut to_acc = load_account(env, to_id)?;
        to_acc.active_token_count = to_acc
            .active_token_count
            .checked_add(1)
            .expect("active token count overflow");
        save_account(env, to_id, &to_acc);
    }
    Ok((new_from, new_to))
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
