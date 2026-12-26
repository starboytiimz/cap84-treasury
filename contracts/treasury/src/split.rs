//! Owner-configured internal settlement, with deterministic integer rounding.

use soroban_sdk::{Address, Env, Vec};

use crate::{storage, DataKey, Error, SplitAllocation, SplitRule};

pub const BASIS_POINTS: u32 = 10_000;
pub const MAX_SPLIT_FEE_BPS: u32 = 1_000;

pub fn load_rule(env: &Env, id: u64) -> Option<SplitRule> {
    let key = DataKey::SplitRule(id);
    let rule = env.storage().persistent().get(&key);
    if rule.is_some() {
        storage::extend_persistent(env, &key);
    }
    rule
}

pub fn save_rule(env: &Env, id: u64, rule: Option<SplitRule>) {
    let key = DataKey::SplitRule(id);
    if let Some(rule) = rule {
        env.storage().persistent().set(&key, &rule);
        storage::extend_persistent(env, &key);
    } else {
        env.storage().persistent().remove(&key);
    }
}

pub fn validate_rule(env: &Env, id: u64, rule: &SplitRule) -> Result<(), Error> {
    if rule.shares.is_empty()
        || rule.shares.len() > storage::MAX_BATCH_SIZE - u32::from(rule.fee_account_id.is_some())
    {
        return Err(Error::InvalidSplitRule);
    }
    let mut shares = rule.shares.clone();
    if let Some(account_id) = rule.fee_account_id {
        if !(1..=MAX_SPLIT_FEE_BPS).contains(&rule.fee_basis_points) {
            return Err(Error::InvalidSplitRule);
        }
        shares.push_back(crate::SplitShare {
            account_id,
            basis_points: rule.fee_basis_points,
        });
    } else if rule.fee_basis_points != 0 {
        return Err(Error::InvalidSplitRule);
    }
    let mut seen = Vec::new(env);
    let mut sum = 0u32;
    for share in shares {
        if share.account_id == id
            || seen.contains(share.account_id)
            || !(1..=BASIS_POINTS).contains(&share.basis_points)
        {
            return Err(Error::InvalidSplitRule);
        }
        storage::require_account_active(&storage::load_account(env, share.account_id)?)?;
        seen.push_back(share.account_id);
        sum += share.basis_points;
    }
    if sum != BASIS_POINTS {
        return Err(Error::InvalidSplitRule);
    }
    Ok(())
}

/// Computes floor(amount * bps / 10,000) across the full positive i128 range.
fn floor_share(amount: i128, bps: u32) -> i128 {
    let denominator = i128::from(BASIS_POINTS);
    let bps = i128::from(bps);
    (amount / denominator) * bps + (amount % denominator) * bps / denominator
}

/// The fee is rounded down; the final ordinary recipient receives all residual units.
pub fn allocate(env: &Env, rule: &SplitRule, amount: i128) -> Result<Vec<SplitAllocation>, Error> {
    if amount <= 0 {
        return Err(Error::InvalidAmount);
    }
    let mut result = Vec::new(env);
    let mut remaining = amount;
    if let Some(account_id) = rule.fee_account_id {
        let portion = floor_share(amount, rule.fee_basis_points);
        remaining -= portion;
        result.push_back(SplitAllocation {
            account_id,
            amount: portion,
        });
    }
    for (index, share) in rule.shares.iter().enumerate() {
        let portion = if index + 1 == rule.shares.len() as usize {
            remaining
        } else {
            floor_share(amount, share.basis_points)
        };
        remaining -= portion;
        result.push_back(SplitAllocation {
            account_id: share.account_id,
            amount: portion,
        });
    }
    Ok(result)
}

pub fn sweep_limit(env: &Env, token: &Address) -> i128 {
    let key = DataKey::SweepLimit(token.clone());
    match env.storage().persistent().get(&key) {
        Some(limit) => {
            storage::extend_persistent(env, &key);
            limit
        }
        None => 0,
    }
}

pub fn set_sweep_limit(env: &Env, token: &Address, limit: i128) -> Result<(), Error> {
    if limit < 0 {
        return Err(Error::InvalidSpendLimit);
    }
    let key = DataKey::SweepLimit(token.clone());
    if limit == 0 {
        env.storage().persistent().remove(&key);
    } else {
        env.storage().persistent().set(&key, &limit);
        storage::extend_persistent(env, &key);
    }
    Ok(())
}
