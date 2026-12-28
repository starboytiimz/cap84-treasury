//! CAP-0084 MuxedContract treasury.
//!
//! One contract address, many virtual sub-accounts. Every sub-account is a
//! `W...` strkey: this contract's `C...` address plus a `u64` routing id.
//! SEP-41 tokens that accept `MuxedAddress` destinations (all Protocol 30
//! token contracts, including the Stellar Asset Contract) carry that id in the
//! `to_muxed_id` field of their `transfer` event, so the same on-chain balance
//! can be attributed to many depositors off-chain, and on-chain through the
//! internal ledger kept here.
//!
//! See `ARCHITECTURE.md` for the full model and its trust assumptions.
#![no_std]
// Generated clients take `&impl IntoVal`; tests borrow freshly built values for
// uniform call sites, which this lint flags as noise.
#![cfg_attr(test, allow(clippy::needless_borrows_for_generic_args))]

mod errors;
mod events;
mod split;
mod storage;
mod types;

#[cfg(test)]
extern crate std;

#[cfg(test)]
mod test;

pub use errors::Error;
pub use types::{
    Account, AccountEntry, AccountStatus, AttributionItem, AttributionReceipt, DataKey,
    MuxedDeposit, OutflowBudget, OutflowUsage, Payout, PayoutTarget, RefAttributionItem,
    SplitAllocation, SplitRule, SplitShare, TokenConfig, TokenSnapshot,
};

use soroban_sdk::{contract, contractimpl, token, Address, BytesN, Env, MuxedAddress, String, Vec};

use events::{
    AccountLabelUpdated, AccountOpened, AccountStatusChanged, AccountTransferred, AdminChanged,
    AdminProposed, AllowlistModeChanged, Attributed, AttributedWithRef, Deposited,
    InternalTransferred, OperatorSpendLimitUpdated, OperatorUpdated, OutflowBudgetUpdated,
    PauseChanged, PayoutAllowlistModeChanged, PayoutDestinationAdded, PayoutDestinationRemoved,
    PayoutDestinationsCleared, SplitRuleUpdated, SweepLimitUpdated, TokenConfigRemoved,
    TokenConfigured, UnattributedSwept, Withdrawn,
};

#[contract]
pub struct Treasury;

#[contractimpl]
impl Treasury {
    pub fn __constructor(env: Env, admin: Address) {
        storage::set_admin(&env, &admin);
        storage::set_paused(&env, false);
    }

    // ---------------------------------------------------------------- registry

    /// Registers a new sub-account owned by `owner` and returns its routing id.
    /// Ids are sequential starting at 1, so they cannot be squatted.
    pub fn open_account(env: Env, owner: Address) -> Result<u64, Error> {
        Self::create_account(&env, owner, None)
    }

    /// Registers a new sub-account with an initial printable-ASCII label
    /// (`1..=64` bytes, without leading or trailing spaces).
    pub fn open_account_labeled(env: Env, owner: Address, label: String) -> Result<u64, Error> {
        storage::validate_label(&label)?;
        Self::create_account(&env, owner, Some(label))
    }

    /// Hands an active sub-account to `new_owner`, revoking any delegated
    /// operator so a former owner's hot key cannot retain spend authority.
    pub fn transfer_account(env: Env, id: u64, new_owner: Address) -> Result<(), Error> {
        storage::require_not_paused(&env)?;
        storage::extend_instance(&env);
        let mut account = storage::load_account(&env, id)?;
        storage::require_account_active(&account)?;
        account.owner.require_auth();
        if account.owner == new_owner {
            return Err(Error::SameOwner);
        }
        storage::add_owner_account(&env, &new_owner, id)?;
        let previous_owner = core::mem::replace(&mut account.owner, new_owner.clone());
        storage::remove_owner_account(&env, &previous_owner, id);
        let cleared_operator = account.operator.take().is_some();
        let cleared_allowlist_mode = account.payout_allowlist_enabled;
        account.payout_allowlist_enabled = false;
        let removed_destinations = storage::clear_payout_destinations(&env, id);
        Self::clear_split_rule(&env, id);
        storage::save_account(&env, id, &account);
        if cleared_operator {
            OperatorUpdated {
                account_id: id,
                operator: None,
            }
            .publish(&env);
        }
        if cleared_allowlist_mode {
            PayoutAllowlistModeChanged {
                account_id: id,
                enabled: false,
            }
            .publish(&env);
        }
        if removed_destinations > 0 {
            PayoutDestinationsCleared {
                account_id: id,
                removed_count: removed_destinations,
            }
            .publish(&env);
        }
        AccountTransferred {
            account_id: id,
            previous_owner,
            new_owner,
        }
        .publish(&env);
        Ok(())
    }

    /// Sets or clears the human/application label on an active sub-account.
    /// Authorised strictly by the sub-account owner.
    pub fn set_account_label(env: Env, id: u64, label: Option<String>) -> Result<(), Error> {
        storage::require_not_paused(&env)?;
        if let Some(ref text) = label {
            storage::validate_label(text)?;
        }
        storage::extend_instance(&env);
        let mut account = storage::load_account(&env, id)?;
        storage::require_account_active(&account)?;
        account.owner.require_auth();
        account.label = label.clone();
        storage::save_account(&env, id, &account);
        AccountLabelUpdated {
            account_id: id,
            label,
        }
        .publish(&env);
        Ok(())
    }

    /// Appoints or revokes a hot operational spender on an active sub-account.
    /// An operator may initiate withdrawals via `withdraw_as`, but cannot alter
    /// ownership, operator delegation, labels or lifecycle status.
    pub fn set_operator(env: Env, id: u64, operator: Option<Address>) -> Result<(), Error> {
        storage::require_not_paused(&env)?;
        storage::extend_instance(&env);
        let mut account = storage::load_account(&env, id)?;
        storage::require_account_active(&account)?;
        account.owner.require_auth();
        if operator.as_ref() == Some(&account.owner) {
            return Err(Error::InvalidOperator);
        }
        account.operator = operator.clone();
        storage::save_account(&env, id, &account);
        OperatorUpdated {
            account_id: id,
            operator,
        }
        .publish(&env);
        Ok(())
    }

    /// Isolates a sub-account from deposits, withdrawals and owner mutations.
    /// Admin-only; permitted even while the treasury is globally paused so an
    /// incident responder can quarantine one sub-account before unpausing.
    pub fn freeze_account(env: Env, id: u64) -> Result<(), Error> {
        let admin = storage::admin(&env);
        admin.require_auth();
        storage::extend_instance(&env);
        let mut account = storage::load_account(&env, id)?;
        storage::require_account_not_closed(&account)?;
        account.status = AccountStatus::Frozen;
        storage::save_account(&env, id, &account);
        AccountStatusChanged {
            account_id: id,
            status: AccountStatus::Frozen,
            actor: admin,
        }
        .publish(&env);
        Ok(())
    }

    /// Restores a frozen sub-account to `Active`. Admin-only.
    pub fn unfreeze_account(env: Env, id: u64) -> Result<(), Error> {
        let admin = storage::admin(&env);
        admin.require_auth();
        storage::extend_instance(&env);
        let mut account = storage::load_account(&env, id)?;
        storage::require_account_not_closed(&account)?;
        account.status = AccountStatus::Active;
        storage::save_account(&env, id, &account);
        AccountStatusChanged {
            account_id: id,
            status: AccountStatus::Active,
            actor: admin,
        }
        .publish(&env);
        Ok(())
    }

    /// Permanently retires an active sub-account once every token balance held
    /// by it has been drained to zero.
    pub fn close_account(env: Env, id: u64) -> Result<(), Error> {
        storage::require_not_paused(&env)?;
        storage::extend_instance(&env);
        let mut account = storage::load_account(&env, id)?;
        storage::require_account_active(&account)?;
        account.owner.require_auth();
        if account.active_token_count != 0 {
            return Err(Error::NonZeroBalance);
        }
        let cleared_operator = account.operator.take().is_some();
        let cleared_allowlist_mode = account.payout_allowlist_enabled;
        account.payout_allowlist_enabled = false;
        let removed_destinations = storage::clear_payout_destinations(&env, id);
        Self::clear_split_rule(&env, id);
        account.status = AccountStatus::Closed;
        storage::save_account(&env, id, &account);
        if cleared_operator {
            OperatorUpdated {
                account_id: id,
                operator: None,
            }
            .publish(&env);
        }
        if cleared_allowlist_mode {
            PayoutAllowlistModeChanged {
                account_id: id,
                enabled: false,
            }
            .publish(&env);
        }
        if removed_destinations > 0 {
            PayoutDestinationsCleared {
                account_id: id,
                removed_count: removed_destinations,
            }
            .publish(&env);
        }
        AccountStatusChanged {
            account_id: id,
            status: AccountStatus::Closed,
            actor: account.owner,
        }
        .publish(&env);
        Ok(())
    }

    pub fn account(env: Env, id: u64) -> Result<Account, Error> {
        storage::load_account(&env, id)
    }

    pub fn account_count(env: Env) -> u64 {
        storage::account_count(&env)
    }

    /// Returns all sub-account routing ids currently owned by `owner`.
    pub fn owner_accounts(env: Env, owner: Address) -> Vec<u64> {
        storage::owner_accounts(&env, &owner)
    }

    /// Paginates sub-accounts starting at `start_id` (clamped to `>= 1`),
    /// returning up to `limit` (`1..=50`) entries.
    pub fn accounts_page(env: Env, start_id: u64, limit: u32) -> Result<Vec<AccountEntry>, Error> {
        storage::accounts_page(&env, start_id, limit)
    }

    // ---------------------------------------- payout allowlist & spend caps

    /// Enables or disables strict outbound beneficiary checking on active
    /// sub-account `id`. When enabled, `withdraw`, `withdraw_as`,
    /// `withdraw_batch` and `transfer_internal` accept only destinations whose
    /// exact `(address, muxed_id)` pair has been registered by the owner.
    pub fn set_payout_allowlist_enabled(env: Env, id: u64, enabled: bool) -> Result<(), Error> {
        storage::require_not_paused(&env)?;
        storage::extend_instance(&env);
        let mut account = storage::load_account(&env, id)?;
        storage::require_account_active(&account)?;
        account.owner.require_auth();
        account.payout_allowlist_enabled = enabled;
        storage::save_account(&env, id, &account);
        PayoutAllowlistModeChanged {
            account_id: id,
            enabled,
        }
        .publish(&env);
        Ok(())
    }

    /// Registers an approved outbound `(address, muxed_id)` beneficiary on
    /// active sub-account `id`. Owner-only; rejects duplicate entries,
    /// unmuxed/self-referential treasury targets, and lists beyond
    /// `MAX_PAYOUT_DESTINATIONS`. Returns the updated allowlist count.
    pub fn add_payout_destination(
        env: Env,
        id: u64,
        destination: MuxedAddress,
    ) -> Result<u32, Error> {
        storage::require_not_paused(&env)?;
        storage::extend_instance(&env);
        let account = storage::load_account(&env, id)?;
        storage::require_account_active(&account)?;
        account.owner.require_auth();
        let (target, count) = storage::add_payout_destination(&env, id, &destination)?;
        PayoutDestinationAdded {
            account_id: id,
            address: target.address,
            muxed_id: target.muxed_id,
        }
        .publish(&env);
        Ok(count)
    }

    /// Removes an `(address, muxed_id)` beneficiary from active sub-account
    /// `id`'s payout allowlist. Owner-only. Returns the remaining count.
    pub fn remove_payout_destination(
        env: Env,
        id: u64,
        destination: MuxedAddress,
    ) -> Result<u32, Error> {
        storage::require_not_paused(&env)?;
        storage::extend_instance(&env);
        let account = storage::load_account(&env, id)?;
        storage::require_account_active(&account)?;
        account.owner.require_auth();
        let (target, remaining) = storage::remove_payout_destination(&env, id, &destination)?;
        PayoutDestinationRemoved {
            account_id: id,
            address: target.address,
            muxed_id: target.muxed_id,
        }
        .publish(&env);
        Ok(remaining)
    }

    /// Clears all saved outbound payout destinations on active sub-account
    /// `id`. Owner-only. Returns the number of entries removed.
    pub fn clear_payout_destinations(env: Env, id: u64) -> Result<u32, Error> {
        storage::require_not_paused(&env)?;
        storage::extend_instance(&env);
        let account = storage::load_account(&env, id)?;
        storage::require_account_active(&account)?;
        account.owner.require_auth();
        let removed_count = storage::clear_payout_destinations(&env, id);
        PayoutDestinationsCleared {
            account_id: id,
            removed_count,
        }
        .publish(&env);
        Ok(removed_count)
    }

    pub fn is_payout_allowlist_enabled(env: Env, id: u64) -> Result<bool, Error> {
        Ok(storage::load_account(&env, id)?.payout_allowlist_enabled)
    }

    pub fn payout_destinations(env: Env, id: u64) -> Result<Vec<PayoutTarget>, Error> {
        storage::load_account(&env, id)?;
        Ok(storage::payout_destinations(&env, id))
    }

    pub fn is_payout_destination_allowed(
        env: Env,
        id: u64,
        destination: MuxedAddress,
    ) -> Result<bool, Error> {
        let account = storage::load_account(&env, id)?;
        Ok(storage::is_payout_destination_allowed(
            &env,
            id,
            &account,
            &destination,
        ))
    }

    /// Sets a per-operation spend ceiling for delegated `operator` calls on
    /// active sub-account `id` in `token` (`0` disables the ceiling). The
    /// sub-account `owner` is never subject to this ceiling.
    pub fn set_operator_spend_limit(
        env: Env,
        id: u64,
        token: Address,
        max_per_op: i128,
    ) -> Result<(), Error> {
        storage::require_not_paused(&env)?;
        storage::extend_instance(&env);
        let account = storage::load_account(&env, id)?;
        storage::require_account_active(&account)?;
        account.owner.require_auth();
        storage::set_operator_spend_limit(&env, id, &token, max_per_op)?;
        OperatorSpendLimitUpdated {
            account_id: id,
            token,
            max_per_op,
        }
        .publish(&env);
        Ok(())
    }

    pub fn operator_spend_limit(env: Env, id: u64, token: Address) -> Result<i128, Error> {
        storage::load_account(&env, id)?;
        Ok(storage::operator_spend_limit(&env, id, &token))
    }

    /// Caps how much of `token` sub-account `id` can send out of the treasury
    /// per rolling window of `window_ledgers`, regardless of who authorises the
    /// payout (owner or operator). Internal `W...` settlements are unaffected.
    /// `max_amount == 0` removes the budget. Owner authorization is required.
    pub fn set_outflow_budget(
        env: Env,
        id: u64,
        token: Address,
        window_ledgers: u32,
        max_amount: i128,
    ) -> Result<(), Error> {
        storage::require_not_paused(&env)?;
        storage::extend_instance(&env);
        let account = storage::load_account(&env, id)?;
        storage::require_account_active(&account)?;
        account.owner.require_auth();
        storage::set_outflow_budget(&env, id, &token, window_ledgers, max_amount)?;
        let window_ledgers = if max_amount == 0 { 0 } else { window_ledgers };
        OutflowBudgetUpdated {
            account_id: id,
            token,
            window_ledgers,
            max_amount,
        }
        .publish(&env);
        Ok(())
    }

    pub fn outflow_budget(
        env: Env,
        id: u64,
        token: Address,
    ) -> Result<Option<OutflowBudget>, Error> {
        storage::load_account(&env, id)?;
        Ok(storage::outflow_budget(&env, id, &token))
    }

    /// Allowance left in the live window; `None` when no budget is configured.
    pub fn outflow_remaining(env: Env, id: u64, token: Address) -> Result<Option<i128>, Error> {
        storage::load_account(&env, id)?;
        Ok(storage::outflow_remaining(&env, id, &token))
    }

    // ------------------------------------------------------------------ ledger

    /// Moves `amount` of `token` from `from` into the treasury and credits the
    /// active sub-account named by the routing id of `to`.
    ///
    /// `to` must be a muxed address (`W...`, or `M...` is rejected too since
    /// its address part cannot equal this contract) whose address part is this
    /// treasury. The transfer is forwarded with the muxed destination intact,
    /// so the token's own `transfer` event also carries `to_muxed_id`.
    ///
    /// The credited amount is verified against the treasury's token balance
    /// delta; tokens that deliver less (or more) than requested are rejected.
    pub fn deposit(
        env: Env,
        from: Address,
        token: Address,
        to: MuxedAddress,
        amount: i128,
    ) -> Result<i128, Error> {
        storage::require_not_paused(&env)?;
        from.require_auth();
        if amount <= 0 {
            return Err(Error::InvalidAmount);
        }
        let treasury = env.current_contract_address();
        let id = to.id().ok_or(Error::NotMuxed)?;
        if to.address() != treasury {
            return Err(Error::WrongTreasury);
        }
        let account = storage::load_account(&env, id)?;
        storage::require_account_active(&account)?;
        storage::check_deposit_policy(&env, &token, amount)?;
        storage::track_token(&env, &token)?;
        storage::extend_instance(&env);

        let client = token::TokenClient::new(&env, &token);
        let before = client.balance(&treasury);
        client.transfer(&from, &to, &amount);
        let received = client
            .balance(&treasury)
            .checked_sub(before)
            .ok_or(Error::TransferMismatch)?;
        if received != amount {
            return Err(Error::TransferMismatch);
        }

        let balance = storage::credit(&env, id, &token, amount);
        Deposited {
            account_id: id,
            token,
            from,
            amount,
            balance,
        }
        .publish(&env);
        Ok(balance)
    }

    /// Atomically pulls `1..=MAX_BATCH_SIZE` CAP-0084 `W...` deposits of
    /// `token` from `from` and credits each target sub-account. Every leg is
    /// validated against routing and per-token deposit bounds before any
    /// external call, and each transfer forwards its `W...` destination so
    /// SEP-41 token events retain `to_muxed_id`. Returns the batch total.
    pub fn deposit_batch(
        env: Env,
        from: Address,
        token: Address,
        deposits: Vec<MuxedDeposit>,
    ) -> Result<i128, Error> {
        storage::require_not_paused(&env)?;
        from.require_auth();
        Self::validate_batch_len(deposits.len())?;

        let treasury = env.current_contract_address();
        let mut total: i128 = 0;
        for leg in deposits.iter() {
            if leg.amount <= 0 {
                return Err(Error::InvalidAmount);
            }
            let id = leg.to.id().ok_or(Error::NotMuxed)?;
            if leg.to.address() != treasury {
                return Err(Error::WrongTreasury);
            }
            let account = storage::load_account(&env, id)?;
            storage::require_account_active(&account)?;
            storage::check_deposit_policy(&env, &token, leg.amount)?;
            total = total
                .checked_add(leg.amount)
                .ok_or(Error::ArithmeticOverflow)?;
        }

        storage::track_token(&env, &token)?;
        storage::extend_instance(&env);

        let client = token::TokenClient::new(&env, &token);
        let before_total = client.balance(&treasury);
        for leg in deposits.iter() {
            let before_leg = client.balance(&treasury);
            client.transfer(&from, &leg.to, &leg.amount);
            let leg_received = client
                .balance(&treasury)
                .checked_sub(before_leg)
                .ok_or(Error::TransferMismatch)?;
            if leg_received != leg.amount {
                return Err(Error::TransferMismatch);
            }
        }
        let total_received = client
            .balance(&treasury)
            .checked_sub(before_total)
            .ok_or(Error::TransferMismatch)?;
        if total_received != total {
            return Err(Error::TransferMismatch);
        }

        for leg in deposits.iter() {
            let id = leg.to.id().expect("validated muxed id");
            let balance = storage::credit(&env, id, &token, leg.amount);
            Deposited {
                account_id: id,
                token: token.clone(),
                from: from.clone(),
                amount: leg.amount,
                balance,
            }
            .publish(&env);
        }
        Ok(total)
    }

    /// Pays `amount` of `token` out of active sub-account `id` to `to`.
    /// Authorised by the sub-account owner. `to` may itself be muxed (e.g. an
    /// exchange `M...` deposit address); its id is passed through to the token.
    pub fn withdraw(
        env: Env,
        id: u64,
        token: Address,
        to: MuxedAddress,
        amount: i128,
    ) -> Result<i128, Error> {
        storage::require_not_paused(&env)?;
        if amount <= 0 {
            return Err(Error::InvalidAmount);
        }
        let account = storage::load_account(&env, id)?;
        storage::require_account_active(&account)?;
        account.owner.require_auth();
        storage::check_payout_allowed(&env, id, &account, &to)?;
        Self::execute_withdraw(&env, id, token, to, amount)
    }

    /// Pays `amount` of `token` out of active sub-account `id` to `to`,
    /// authorised by `caller`, who must be either the sub-account owner or its
    /// delegated operator.
    pub fn withdraw_as(
        env: Env,
        caller: Address,
        id: u64,
        token: Address,
        to: MuxedAddress,
        amount: i128,
    ) -> Result<i128, Error> {
        storage::require_not_paused(&env)?;
        if amount <= 0 {
            return Err(Error::InvalidAmount);
        }
        let account = storage::load_account(&env, id)?;
        storage::require_account_active(&account)?;
        storage::require_spender_authorized(&account, &caller)?;
        storage::check_operator_spend_limit(&env, id, &account, &caller, &token, amount)?;
        storage::check_payout_allowed(&env, id, &account, &to)?;
        Self::execute_withdraw(&env, id, token, to, amount)
    }

    /// Pays multiple destinations out of active sub-account `id` in one atomic
    /// debit. Authorised by `caller` (owner or delegated operator). Debits the
    /// full batch total before making any external token calls, while emitting
    /// a `Withdrawn` event with the running post-leg balance for each leg.
    pub fn withdraw_batch(
        env: Env,
        caller: Address,
        id: u64,
        token: Address,
        payouts: Vec<Payout>,
    ) -> Result<i128, Error> {
        storage::require_not_paused(&env)?;
        Self::validate_batch_len(payouts.len())?;
        let mut total: i128 = 0;
        for leg in payouts.iter() {
            if leg.amount <= 0 {
                return Err(Error::InvalidAmount);
            }
            total = total
                .checked_add(leg.amount)
                .ok_or(Error::ArithmeticOverflow)?;
        }

        let account = storage::load_account(&env, id)?;
        storage::require_account_active(&account)?;
        storage::require_spender_authorized(&account, &caller)?;
        storage::check_operator_spend_limit(&env, id, &account, &caller, &token, total)?;
        for leg in payouts.iter() {
            storage::check_payout_allowed(&env, id, &account, &leg.to)?;
        }
        storage::extend_instance(&env);
        storage::consume_outflow(&env, id, &token, total)?;

        // Effects before external interactions: debit the entire batch first.
        let final_balance = storage::debit(&env, id, &token, total)?;
        let mut running_balance = final_balance
            .checked_add(total)
            .ok_or(Error::ArithmeticOverflow)?;
        let treasury = env.current_contract_address();
        let client = token::TokenClient::new(&env, &token);

        for leg in payouts.iter() {
            running_balance -= leg.amount;
            client.transfer(&treasury, &leg.to, &leg.amount);
            Withdrawn {
                account_id: id,
                token: token.clone(),
                to: leg.to.address(),
                to_muxed_id: leg.to.id(),
                amount: leg.amount,
                balance: running_balance,
            }
            .publish(&env);
        }
        Ok(final_balance)
    }

    /// Settles `amount` of `token` from active sub-account `from_id` directly
    /// to another active sub-account of this treasury addressed by its CAP-0084
    /// `W...` `MuxedAddress`, with zero external token calls and unchanged
    /// total treasury liability. Authorised by `caller` (owner or operator of
    /// `from_id`). Returns `(from_balance, to_balance)`.
    pub fn transfer_internal(
        env: Env,
        caller: Address,
        from_id: u64,
        token: Address,
        to: MuxedAddress,
        amount: i128,
    ) -> Result<(i128, i128), Error> {
        storage::require_not_paused(&env)?;
        if amount <= 0 {
            return Err(Error::InvalidAmount);
        }
        let to_id = to.id().ok_or(Error::NotMuxed)?;
        if to.address() != env.current_contract_address() {
            return Err(Error::WrongTreasury);
        }
        if from_id == to_id {
            return Err(Error::SelfTransfer);
        }

        let from_account = storage::load_account(&env, from_id)?;
        storage::require_account_active(&from_account)?;
        storage::require_spender_authorized(&from_account, &caller)?;
        storage::check_operator_spend_limit(&env, from_id, &from_account, &caller, &token, amount)?;
        storage::check_payout_allowed(&env, from_id, &from_account, &to)?;

        let to_account = storage::load_account(&env, to_id)?;
        storage::require_account_active(&to_account)?;

        storage::extend_instance(&env);
        let (from_balance, to_balance) =
            storage::transfer_book(&env, from_id, to_id, &token, amount)?;
        InternalTransferred {
            from_account_id: from_id,
            to_account_id: to_id,
            token,
            caller,
            amount,
            from_balance,
            to_balance,
        }
        .publish(&env);
        Ok((from_balance, to_balance))
    }

    /// Sets or clears the source account's programmable split. Owner authorization is required.
    pub fn set_split_rule(env: Env, id: u64, rule: Option<SplitRule>) -> Result<(), Error> {
        storage::require_not_paused(&env)?;
        let account = storage::load_account(&env, id)?;
        storage::require_account_active(&account)?;
        account.owner.require_auth();
        if let Some(rule) = &rule {
            split::validate_rule(&env, id, rule)?;
        }
        let enabled = rule.is_some();
        storage::extend_instance(&env);
        split::save_rule(&env, id, rule);
        SplitRuleUpdated {
            account_id: id,
            enabled,
        }
        .publish(&env);
        Ok(())
    }

    pub fn split_rule(env: Env, id: u64) -> Result<Option<SplitRule>, Error> {
        storage::load_account(&env, id)?;
        Ok(split::load_rule(&env, id))
    }

    /// Previews the allocation in smallest token units, including zero-value legs.
    pub fn quote_split(env: Env, id: u64, amount: i128) -> Result<Vec<SplitAllocation>, Error> {
        storage::require_account_active(&storage::load_account(&env, id)?)?;
        let rule = split::load_rule(&env, id).ok_or(Error::SplitRuleMissing)?;
        split::validate_rule(&env, id, &rule)?;
        split::allocate(&env, &rule, amount)
    }

    /// Atomically moves a gross amount to the configured internal recipients.
    pub fn execute_split(
        env: Env,
        caller: Address,
        id: u64,
        token: Address,
        amount: i128,
    ) -> Result<Vec<SplitAllocation>, Error> {
        storage::require_not_paused(&env)?;
        let account = storage::load_account(&env, id)?;
        storage::require_account_active(&account)?;
        storage::require_spender_authorized(&account, &caller)?;
        let allocations = Self::quote_split(env.clone(), id, amount)?;
        storage::check_operator_spend_limit(&env, id, &account, &caller, &token, amount)?;
        if storage::balance(&env, id, &token) < amount {
            return Err(Error::InsufficientBalance);
        }
        for allocation in allocations.iter() {
            let target = PayoutTarget {
                address: env.current_contract_address(),
                muxed_id: Some(allocation.account_id),
            };
            if !storage::is_payout_target_allowed(&env, id, &account, &target) {
                return Err(Error::PayoutDestinationNotAllowed);
            }
        }
        storage::extend_instance(&env);
        for allocation in allocations.iter() {
            if allocation.amount == 0 {
                continue;
            }
            let (from_balance, to_balance) =
                storage::transfer_book(&env, id, allocation.account_id, &token, allocation.amount)?;
            InternalTransferred {
                from_account_id: id,
                to_account_id: allocation.account_id,
                token: token.clone(),
                caller: caller.clone(),
                amount: allocation.amount,
                from_balance,
                to_balance,
            }
            .publish(&env);
        }
        Ok(allocations)
    }

    /// Credits `amount` of funds that reached the treasury through a plain
    /// SEP-41 transfer to a `W...` (which cannot run treasury code) to the
    /// sub-account the token event named. Permitted on both `Active` and
    /// `Frozen` accounts so ledger liabilities track funds already held on
    /// chain; rejected on `Closed` accounts.
    pub fn attribute(env: Env, token: Address, id: u64, amount: i128) -> Result<i128, Error> {
        storage::require_not_paused(&env)?;
        let admin = storage::admin(&env);
        admin.require_auth();
        if amount <= 0 {
            return Err(Error::InvalidAmount);
        }
        let account = storage::load_account(&env, id)?;
        storage::require_account_not_closed(&account)?;
        storage::extend_instance(&env);

        if amount > Self::unattributed(env.clone(), token.clone()) {
            return Err(Error::InsufficientUnattributed);
        }
        storage::track_token(&env, &token)?;
        let balance = storage::credit(&env, id, &token, amount);
        Attributed {
            account_id: id,
            token,
            amount,
            balance,
        }
        .publish(&env);
        Ok(balance)
    }

    /// Atomically attributes up to `MAX_BATCH_SIZE` direct SEP-41 `W...`
    /// transfers for `token` in a single admin call, checking the treasury's
    /// external token balance only once. Returns the total credited amount.
    pub fn attribute_batch(
        env: Env,
        token: Address,
        items: Vec<AttributionItem>,
    ) -> Result<i128, Error> {
        storage::require_not_paused(&env)?;
        let admin = storage::admin(&env);
        admin.require_auth();
        Self::validate_batch_len(items.len())?;

        let mut total: i128 = 0;
        for item in items.iter() {
            if item.amount <= 0 {
                return Err(Error::InvalidAmount);
            }
            let account = storage::load_account(&env, item.account_id)?;
            storage::require_account_not_closed(&account)?;
            total = total
                .checked_add(item.amount)
                .ok_or(Error::ArithmeticOverflow)?;
        }

        if total > Self::unattributed(env.clone(), token.clone()) {
            return Err(Error::InsufficientUnattributed);
        }
        storage::track_token(&env, &token)?;
        storage::extend_instance(&env);

        for item in items.iter() {
            let balance = storage::credit(&env, item.account_id, &token, item.amount);
            Attributed {
                account_id: item.account_id,
                token: token.clone(),
                amount: item.amount,
                balance,
            }
            .publish(&env);
        }
        Ok(total)
    }

    /// Replay-safe attribution of a direct SEP-41 `W...` transfer keyed by a
    /// deterministic 32-byte external event digest (`external_ref`). Records an
    /// immutable `AttributionReceipt` so retried indexer submissions fail closed
    /// with `DuplicateAttributionRef` rather than double-crediting.
    pub fn attribute_with_ref(
        env: Env,
        token: Address,
        external_ref: BytesN<32>,
        id: u64,
        amount: i128,
    ) -> Result<i128, Error> {
        storage::require_not_paused(&env)?;
        let admin = storage::admin(&env);
        admin.require_auth();
        storage::validate_attribution_ref(&external_ref)?;
        if storage::has_attribution_receipt(&env, &external_ref) {
            return Err(Error::DuplicateAttributionRef);
        }
        if amount <= 0 {
            return Err(Error::InvalidAmount);
        }
        let account = storage::load_account(&env, id)?;
        storage::require_account_not_closed(&account)?;
        if amount > Self::unattributed(env.clone(), token.clone()) {
            return Err(Error::InsufficientUnattributed);
        }
        storage::track_token(&env, &token)?;
        storage::extend_instance(&env);

        let receipt = AttributionReceipt {
            account_id: id,
            token: token.clone(),
            amount,
            attributed_at_ledger: env.ledger().sequence(),
        };
        storage::save_attribution_receipt(&env, &external_ref, &receipt);
        let balance = storage::credit(&env, id, &token, amount);
        AttributedWithRef {
            external_ref,
            account_id: id,
            token,
            amount,
            balance,
        }
        .publish(&env);
        Ok(balance)
    }

    /// Atomically attributes `1..=MAX_BATCH_SIZE` direct SEP-41 `W...`
    /// transfers with per-item `BytesN<32>` idempotency keys. Rejects duplicate
    /// references both against prior ledgers and within the submitted batch
    /// before mutating any state.
    pub fn attribute_batch_with_ref(
        env: Env,
        token: Address,
        items: Vec<RefAttributionItem>,
    ) -> Result<i128, Error> {
        storage::require_not_paused(&env)?;
        let admin = storage::admin(&env);
        admin.require_auth();
        let len = items.len();
        Self::validate_batch_len(len)?;

        let mut total: i128 = 0;
        for idx in 0..len {
            let item = items.get(idx).expect("index within len");
            storage::validate_attribution_ref(&item.external_ref)?;
            if storage::has_attribution_receipt(&env, &item.external_ref) {
                return Err(Error::DuplicateAttributionRef);
            }
            for prev_idx in 0..idx {
                let prev = items.get(prev_idx).expect("prev_idx < idx");
                if prev.external_ref == item.external_ref {
                    return Err(Error::DuplicateAttributionRef);
                }
            }
            if item.amount <= 0 {
                return Err(Error::InvalidAmount);
            }
            let account = storage::load_account(&env, item.account_id)?;
            storage::require_account_not_closed(&account)?;
            total = total
                .checked_add(item.amount)
                .ok_or(Error::ArithmeticOverflow)?;
        }

        if total > Self::unattributed(env.clone(), token.clone()) {
            return Err(Error::InsufficientUnattributed);
        }
        storage::track_token(&env, &token)?;
        storage::extend_instance(&env);

        let ledger_seq = env.ledger().sequence();
        for item in items.iter() {
            let receipt = AttributionReceipt {
                account_id: item.account_id,
                token: token.clone(),
                amount: item.amount,
                attributed_at_ledger: ledger_seq,
            };
            storage::save_attribution_receipt(&env, &item.external_ref, &receipt);
            let balance = storage::credit(&env, item.account_id, &token, item.amount);
            AttributedWithRef {
                external_ref: item.external_ref,
                account_id: item.account_id,
                token: token.clone(),
                amount: item.amount,
                balance,
            }
            .publish(&env);
        }
        Ok(total)
    }

    pub fn is_ref_attributed(env: Env, external_ref: BytesN<32>) -> bool {
        storage::has_attribution_receipt(&env, &external_ref)
    }

    pub fn attribution_receipt(env: Env, external_ref: BytesN<32>) -> Option<AttributionReceipt> {
        storage::attribution_receipt(&env, &external_ref)
    }

    /// Ledger balance of sub-account `id` in `token`.
    pub fn balance_of(env: Env, id: u64, token: Address) -> i128 {
        storage::balance(&env, id, &token)
    }

    /// Ledger balances of registered sub-account `id` across up to
    /// `MAX_BATCH_SIZE` tokens in the exact order requested.
    pub fn balances_of(env: Env, id: u64, tokens: Vec<Address>) -> Result<Vec<i128>, Error> {
        Self::validate_batch_len(tokens.len())?;
        storage::load_account(&env, id)?;
        let mut out = Vec::new(&env);
        for tok in tokens.iter() {
            out.push_back(storage::balance(&env, id, &tok));
        }
        Ok(out)
    }

    /// Sum of all sub-account balances in `token`.
    pub fn liability(env: Env, token: Address) -> i128 {
        storage::liability(&env, &token)
    }

    /// Token held by the treasury that no sub-account has been credited for.
    /// Negative if the token contract removed funds (e.g. a clawback).
    pub fn unattributed(env: Env, token: Address) -> i128 {
        let held = token::TokenClient::new(&env, &token).balance(&env.current_contract_address());
        held - storage::liability(&env, &token)
    }

    /// Refunds or sweeps `amount` of unattributed `token` (e.g. a plain SEP-41
    /// transfer sent to an unregistered or closed `W...` memo id) to `to`.
    /// Admin-only. Strictly bounded by `unattributed(token)` and verified
    /// post-transfer so sub-account liabilities can never be touched.
    pub fn sweep_unattributed(
        env: Env,
        token: Address,
        to: MuxedAddress,
        amount: i128,
    ) -> Result<i128, Error> {
        storage::require_not_paused(&env)?;
        let admin = storage::admin(&env);
        admin.require_auth();
        if amount <= 0 {
            return Err(Error::InvalidAmount);
        }
        let treasury = env.current_contract_address();
        if to.address() == treasury {
            return Err(Error::SelfTransfer);
        }
        let limit = split::sweep_limit(&env, &token);
        if limit > 0 && amount > limit {
            return Err(Error::SweepLimitExceeded);
        }
        let available = Self::unattributed(env.clone(), token.clone());
        if amount > available {
            return Err(Error::InsufficientUnattributed);
        }
        let expected_remaining = available - amount;
        storage::extend_instance(&env);

        token::TokenClient::new(&env, &token).transfer(&treasury, &to, &amount);
        let actual_remaining = Self::unattributed(env.clone(), token.clone());
        if actual_remaining != expected_remaining {
            return Err(Error::TransferMismatch);
        }

        UnattributedSwept {
            token,
            to: to.address(),
            to_muxed_id: to.id(),
            amount,
            remaining_unattributed: actual_remaining,
            admin,
        }
        .publish(&env);
        Ok(actual_remaining)
    }

    /// Admin-managed per-token recovery ceiling; zero disables the additional cap.
    pub fn set_sweep_limit(env: Env, token: Address, max_per_op: i128) -> Result<(), Error> {
        let admin = storage::admin(&env);
        admin.require_auth();
        split::set_sweep_limit(&env, &token, max_per_op)?;
        storage::extend_instance(&env);
        SweepLimitUpdated {
            token,
            max_per_op,
            admin,
        }
        .publish(&env);
        Ok(())
    }

    pub fn sweep_limit(env: Env, token: Address) -> i128 {
        split::sweep_limit(&env, &token)
    }

    // ---------------------------------------------------------- token policy

    pub fn is_allowlist_enabled(env: Env) -> bool {
        storage::is_allowlist_enabled(&env)
    }

    /// Toggles strict token allowlist mode for `deposit`. Admin-only; works
    /// while paused so policy can be tightened during incident response.
    pub fn set_allowlist_enabled(env: Env, enabled: bool) {
        let admin = storage::admin(&env);
        admin.require_auth();
        storage::extend_instance(&env);
        storage::set_allowlist_enabled(&env, enabled);
        AllowlistModeChanged { enabled, admin }.publish(&env);
    }

    pub fn token_config(env: Env, token: Address) -> Option<TokenConfig> {
        storage::token_config(&env, &token)
    }

    /// Lists every distinct SEP-41 token contract configured or credited in
    /// this treasury, in first-seen order.
    pub fn tracked_tokens(env: Env) -> Vec<Address> {
        storage::tracked_tokens(&env)
    }

    /// Returns a single-call solvency and effective deposit-policy snapshot for
    /// `token`.
    pub fn token_snapshot(env: Env, token: Address) -> TokenSnapshot {
        Self::build_token_snapshot(&env, token)
    }

    /// Returns solvency and effective deposit-policy snapshots across
    /// `1..=MAX_BATCH_SIZE` requested tokens in order.
    pub fn token_snapshots(env: Env, tokens: Vec<Address>) -> Result<Vec<TokenSnapshot>, Error> {
        Self::validate_batch_len(tokens.len())?;
        let mut out = Vec::new(&env);
        for tok in tokens.iter() {
            out.push_back(Self::build_token_snapshot(&env, tok));
        }
        Ok(out)
    }

    /// Sets per-token deposit admission policy (allow/deny and min/max bounds).
    /// Admin-only; never restricts withdrawals or internal transfers of already
    /// credited sub-account balances.
    pub fn configure_token(env: Env, token: Address, config: TokenConfig) -> Result<(), Error> {
        let admin = storage::admin(&env);
        admin.require_auth();
        storage::validate_token_config(&config)?;
        storage::track_token(&env, &token)?;
        storage::extend_instance(&env);
        storage::save_token_config(&env, &token, &config);
        TokenConfigured {
            token,
            allowed: config.allowed,
            min_deposit: config.min_deposit,
            max_deposit: config.max_deposit,
            admin,
        }
        .publish(&env);
        Ok(())
    }

    /// Clears a custom per-token policy so the token falls back to the global
    /// `is_allowlist_enabled` default. Admin-only.
    pub fn remove_token_config(env: Env, token: Address) {
        let admin = storage::admin(&env);
        admin.require_auth();
        storage::extend_instance(&env);
        storage::remove_token_config(&env, &token);
        TokenConfigRemoved { token, admin }.publish(&env);
    }

    // ------------------------------------------------------------------- admin

    pub fn admin(env: Env) -> Address {
        storage::admin(&env)
    }

    pub fn is_paused(env: Env) -> bool {
        storage::is_paused(&env)
    }

    /// Halts account opening, deposits, withdrawals and attribution.
    pub fn pause(env: Env) {
        Self::set_paused(&env, true);
    }

    pub fn unpause(env: Env) {
        Self::set_paused(&env, false);
    }

    /// First half of the two-step admin handover.
    pub fn propose_admin(env: Env, proposed: Address) {
        let admin = storage::admin(&env);
        admin.require_auth();
        storage::extend_instance(&env);
        storage::set_pending_admin(&env, &proposed);
        AdminProposed { admin, proposed }.publish(&env);
    }

    /// Second half: the proposed admin takes over.
    pub fn accept_admin(env: Env) -> Result<(), Error> {
        let pending = storage::pending_admin(&env).ok_or(Error::NotPendingAdmin)?;
        pending.require_auth();
        storage::extend_instance(&env);
        let previous = storage::admin(&env);
        storage::set_admin(&env, &pending);
        storage::clear_pending_admin(&env);
        AdminChanged {
            previous,
            current: pending,
        }
        .publish(&env);
        Ok(())
    }

    pub fn pending_admin(env: Env) -> Option<Address> {
        storage::pending_admin(&env)
    }
}

impl Treasury {
    fn clear_split_rule(env: &Env, id: u64) {
        if split::load_rule(env, id).is_some() {
            split::save_rule(env, id, None);
            SplitRuleUpdated {
                account_id: id,
                enabled: false,
            }
            .publish(env);
        }
    }

    fn validate_batch_len(len: u32) -> Result<(), Error> {
        if len == 0 {
            Err(Error::EmptyBatch)
        } else if len > storage::MAX_BATCH_SIZE {
            Err(Error::BatchTooLarge)
        } else {
            Ok(())
        }
    }

    fn create_account(env: &Env, owner: Address, label: Option<String>) -> Result<u64, Error> {
        storage::require_not_paused(env)?;
        owner.require_auth();
        storage::extend_instance(env);

        let id = storage::allocate_account_id(env)?;
        storage::add_owner_account(env, &owner, id)?;
        let account = Account {
            owner: owner.clone(),
            operator: None,
            label: label.clone(),
            status: AccountStatus::Active,
            payout_allowlist_enabled: false,
            active_token_count: 0,
            opened_at_ledger: env.ledger().sequence(),
        };
        storage::save_account(env, id, &account);
        AccountOpened {
            account_id: id,
            owner,
        }
        .publish(env);
        if label.is_some() {
            AccountLabelUpdated {
                account_id: id,
                label,
            }
            .publish(env);
        }
        Ok(id)
    }

    fn execute_withdraw(
        env: &Env,
        id: u64,
        token: Address,
        to: MuxedAddress,
        amount: i128,
    ) -> Result<i128, Error> {
        storage::extend_instance(env);
        storage::consume_outflow(env, id, &token, amount)?;
        // Effects before the external call.
        let balance = storage::debit(env, id, &token, amount)?;
        token::TokenClient::new(env, &token).transfer(
            &env.current_contract_address(),
            &to,
            &amount,
        );
        Withdrawn {
            account_id: id,
            token,
            to: to.address(),
            to_muxed_id: to.id(),
            amount,
            balance,
        }
        .publish(env);
        Ok(balance)
    }

    fn set_paused(env: &Env, paused: bool) {
        let admin = storage::admin(env);
        admin.require_auth();
        storage::extend_instance(env);
        storage::set_paused(env, paused);
        PauseChanged { paused, admin }.publish(env);
    }

    fn build_token_snapshot(env: &Env, token: Address) -> TokenSnapshot {
        let held = token::TokenClient::new(env, &token).balance(&env.current_contract_address());
        let liability = storage::liability(env, &token);
        let policy = storage::effective_token_policy(env, &token);
        TokenSnapshot {
            token,
            held,
            liability,
            unattributed: held - liability,
            allowed: policy.allowed,
            min_deposit: policy.min_deposit,
            max_deposit: policy.max_deposit,
        }
    }
}
