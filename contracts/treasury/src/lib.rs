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
mod storage;
mod types;

#[cfg(test)]
extern crate std;

#[cfg(test)]
mod test;

pub use errors::Error;
pub use types::{Account, DataKey};

use soroban_sdk::{contract, contractimpl, token, Address, Env, MuxedAddress};

use events::{
    AccountOpened, AccountTransferred, AdminChanged, AdminProposed, Attributed, Deposited,
    PauseChanged, Withdrawn,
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
        storage::require_not_paused(&env)?;
        owner.require_auth();
        storage::extend_instance(&env);

        let id = storage::allocate_account_id(&env)?;
        let account = Account {
            owner: owner.clone(),
            opened_at_ledger: env.ledger().sequence(),
        };
        storage::save_account(&env, id, &account);
        AccountOpened {
            account_id: id,
            owner,
        }
        .publish(&env);
        Ok(id)
    }

    /// Hands a sub-account to `new_owner`. Authorised by the current owner.
    pub fn transfer_account(env: Env, id: u64, new_owner: Address) -> Result<(), Error> {
        storage::require_not_paused(&env)?;
        storage::extend_instance(&env);
        let mut account = storage::load_account(&env, id)?;
        account.owner.require_auth();
        if account.owner == new_owner {
            return Err(Error::SameOwner);
        }
        let previous_owner = core::mem::replace(&mut account.owner, new_owner.clone());
        storage::save_account(&env, id, &account);
        AccountTransferred {
            account_id: id,
            previous_owner,
            new_owner,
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

    // ------------------------------------------------------------------ ledger

    /// Moves `amount` of `token` from `from` into the treasury and credits the
    /// sub-account named by the routing id of `to`.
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
        storage::load_account(&env, id)?;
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

    /// Pays `amount` of `token` out of sub-account `id` to `to`. Authorised by
    /// the sub-account owner. `to` may itself be muxed (e.g. an exchange `M...`
    /// deposit address); its id is passed through to the token.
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
        account.owner.require_auth();
        storage::extend_instance(&env);

        // Effects before the external call.
        let balance = storage::debit(&env, id, &token, amount)?;
        token::TokenClient::new(&env, &token).transfer(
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
        .publish(&env);
        Ok(balance)
    }

    /// Credits `amount` of funds that reached the treasury through a plain
    /// SEP-41 transfer to a `W...` (which cannot run treasury code) to the
    /// sub-account the token event named. The admin reads the id from the
    /// token's `to_muxed_id`, typically via the indexer.
    pub fn attribute(env: Env, token: Address, id: u64, amount: i128) -> Result<i128, Error> {
        storage::require_not_paused(&env)?;
        let admin = storage::admin(&env);
        admin.require_auth();
        if amount <= 0 {
            return Err(Error::InvalidAmount);
        }
        storage::load_account(&env, id)?;
        storage::extend_instance(&env);

        if amount > Self::unattributed(env.clone(), token.clone()) {
            return Err(Error::InsufficientUnattributed);
        }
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

    /// Ledger balance of sub-account `id` in `token`.
    pub fn balance_of(env: Env, id: u64, token: Address) -> i128 {
        storage::balance(&env, id, &token)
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
    fn set_paused(env: &Env, paused: bool) {
        let admin = storage::admin(env);
        admin.require_auth();
        storage::extend_instance(env);
        storage::set_paused(env, paused);
        PauseChanged { paused, admin }.publish(env);
    }
}
