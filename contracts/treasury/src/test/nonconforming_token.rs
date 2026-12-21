//! Tokens that do not behave like a plain SEP-41 balance ledger must never be
//! able to desynchronise the treasury's books from what it really holds.

use soroban_sdk::{
    contract, contractimpl, contracttype, testutils::Address as _, Address, Env, MuxedAddress,
};

use super::Fixture;
use crate::Error;

#[contracttype]
enum Key {
    Balance(Address),
    FeeBps,
}

/// Minimal token: `transfer` burns `fee_bps` of the amount on the way, and
/// `seize` lets the test remove funds from a holder like a clawback would.
#[contract]
struct LossyToken;

#[contractimpl]
impl LossyToken {
    pub fn __constructor(env: Env, fee_bps: i128) {
        env.storage().instance().set(&Key::FeeBps, &fee_bps);
    }

    pub fn mint(env: Env, to: Address, amount: i128) {
        let held = Self::balance(env.clone(), to.clone());
        env.storage()
            .persistent()
            .set(&Key::Balance(to), &(held + amount));
    }

    pub fn seize(env: Env, from: Address, amount: i128) {
        let held = Self::balance(env.clone(), from.clone());
        env.storage()
            .persistent()
            .set(&Key::Balance(from), &(held - amount));
    }

    pub fn balance(env: Env, id: Address) -> i128 {
        env.storage()
            .persistent()
            .get(&Key::Balance(id))
            .unwrap_or(0)
    }

    pub fn transfer(env: Env, from: Address, to: MuxedAddress, amount: i128) {
        from.require_auth();
        let fee_bps: i128 = env.storage().instance().get(&Key::FeeBps).unwrap();
        let received = amount - amount * fee_bps / 10_000;
        let to = to.address();
        Self::seize(env.clone(), from, amount);
        Self::mint(env, to, received);
    }
}

fn lossy_token<'a>(f: &Fixture<'a>, fee_bps: i128) -> (Address, LossyTokenClient<'a>) {
    let address = f.env.register(LossyToken, (fee_bps,));
    let client = LossyTokenClient::new(&f.env, &address);
    (address, client)
}

#[test]
fn fee_on_transfer_token_is_rejected_instead_of_over_crediting() {
    let f = Fixture::new();
    let (id, _) = f.open();
    let (token, client) = lossy_token(&f, 100); // 1% fee
    let payer = Address::generate(&f.env);
    client.mint(&payer, &1_000);

    assert_eq!(
        f.client
            .try_deposit(&payer, &token, &f.w_address(id), &1_000),
        Err(Ok(Error::TransferMismatch))
    );
    assert_eq!(f.client.balance_of(&id, &token), 0);
    assert_eq!(
        client.balance(&payer),
        1_000,
        "failed deposit must roll back"
    );
    assert_eq!(client.balance(&f.treasury), 0);
}

#[test]
fn zero_fee_instance_of_the_same_token_is_accepted() {
    let f = Fixture::new();
    let (id, _) = f.open();
    let (token, client) = lossy_token(&f, 0);
    let payer = Address::generate(&f.env);
    client.mint(&payer, &500);

    assert_eq!(
        f.client.deposit(&payer, &token, &f.w_address(id), &500),
        500
    );
    assert_eq!(client.balance(&f.treasury), 500);
}

#[test]
fn tokens_are_ledgered_independently_so_a_bad_token_cannot_touch_good_balances() {
    let f = Fixture::new();
    let (id, _) = f.open();
    let honest_payer = f.funded(300);
    f.client
        .deposit(&honest_payer, &f.token, &f.w_address(id), &300);

    let (bad, bad_client) = lossy_token(&f, 0);
    let attacker = Address::generate(&f.env);
    bad_client.mint(&attacker, &10_i128.pow(30));
    f.client
        .deposit(&attacker, &bad, &f.w_address(id), &10_i128.pow(30));

    assert_eq!(f.client.balance_of(&id, &f.token), 300);
    let dest = Address::generate(&f.env);
    assert_eq!(
        f.client.try_withdraw(&id, &f.token, &dest, &301),
        Err(Ok(Error::InsufficientBalance))
    );
}

#[test]
fn clawback_surfaces_as_negative_unattributed_and_blocks_attribution() {
    let f = Fixture::new();
    let (id, _) = f.open();
    let (token, client) = lossy_token(&f, 0);
    let payer = Address::generate(&f.env);
    client.mint(&payer, &100);
    f.client.deposit(&payer, &token, &f.w_address(id), &100);

    client.seize(&f.treasury, &40);
    assert_eq!(f.client.liability(&token), 100);
    assert_eq!(f.client.unattributed(&token), -40);
    assert_eq!(
        f.client.try_attribute(&token, &id, &1),
        Err(Ok(Error::InsufficientUnattributed))
    );
}
