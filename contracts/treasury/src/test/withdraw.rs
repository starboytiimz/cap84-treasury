use soroban_sdk::{
    testutils::{Address as _, Events as _, MockAuth, MockAuthInvoke, MuxedAddress as _},
    Address, Event, IntoVal, MuxedAddress,
};

use super::Fixture;
use crate::{events::Withdrawn, Error};

/// Fixture with `balance` of the token credited to a fresh sub-account.
fn funded_account<'a>(f: &Fixture<'a>, balance: i128) -> (u64, Address) {
    let (id, owner) = f.open();
    let payer = f.funded(balance);
    f.client
        .deposit(&payer, &f.token, &f.w_address(id), &balance);
    (id, owner)
}

#[test]
fn owner_withdraws_and_ledger_is_debited() {
    let f = Fixture::new();
    let (id, owner) = funded_account(&f, 500);
    let dest = Address::generate(&f.env);

    assert_eq!(f.client.withdraw(&id, &f.token, &dest, &180), 320);
    assert_eq!(f.env.auths()[0].0, owner);
    assert_eq!(f.token_client.balance(&dest), 180);
    assert_eq!(f.token_client.balance(&f.treasury), 320);
    assert_eq!(f.client.balance_of(&id, &f.token), 320);
    assert_eq!(f.client.liability(&f.token), 320);
    assert_eq!(f.client.unattributed(&f.token), 0);
}

#[test]
fn full_withdrawal_leaves_a_zero_balance() {
    let f = Fixture::new();
    let (id, _) = funded_account(&f, 42);
    let dest = Address::generate(&f.env);
    assert_eq!(f.client.withdraw(&id, &f.token, &dest, &42), 0);
    assert_eq!(f.client.balance_of(&id, &f.token), 0);
    assert_eq!(f.client.liability(&f.token), 0);
    assert_eq!(f.token_client.balance(&f.treasury), 0);
}

#[test]
fn overdraw_is_rejected_atomically() {
    let f = Fixture::new();
    let (id, _) = funded_account(&f, 100);
    let dest = Address::generate(&f.env);
    assert_eq!(
        f.client.try_withdraw(&id, &f.token, &dest, &101),
        Err(Ok(Error::InsufficientBalance))
    );
    assert_eq!(f.client.balance_of(&id, &f.token), 100);
    assert_eq!(f.token_client.balance(&dest), 0);
}

#[test]
fn a_sub_account_cannot_spend_another_sub_accounts_funds() {
    let f = Fixture::new();
    let (rich, _) = funded_account(&f, 1_000);
    let (poor, _) = f.open();
    let dest = Address::generate(&f.env);
    // The treasury physically holds 1_000, but `poor` is owed nothing.
    assert_eq!(
        f.client.try_withdraw(&poor, &f.token, &dest, &1),
        Err(Ok(Error::InsufficientBalance))
    );
    assert_eq!(f.client.balance_of(&rich, &f.token), 1_000);
}

#[test]
fn unattributed_funds_are_not_withdrawable_by_owners() {
    let f = Fixture::new();
    let (id, _) = f.open();
    let payer = f.funded(60);
    f.token_client.transfer(&payer, &f.w_address(id), &60);
    let dest = Address::generate(&f.env);
    assert_eq!(
        f.client.try_withdraw(&id, &f.token, &dest, &60),
        Err(Ok(Error::InsufficientBalance))
    );
}

#[test]
fn non_positive_withdrawals_are_rejected() {
    let f = Fixture::new();
    let (id, _) = funded_account(&f, 10);
    let dest = Address::generate(&f.env);
    for amount in [0_i128, -5] {
        assert_eq!(
            f.client.try_withdraw(&id, &f.token, &dest, &amount),
            Err(Ok(Error::InvalidAmount))
        );
    }
}

#[test]
fn unknown_account_cannot_withdraw() {
    let f = Fixture::new();
    let dest = Address::generate(&f.env);
    assert_eq!(
        f.client.try_withdraw(&5, &f.token, &dest, &1),
        Err(Ok(Error::UnknownAccount))
    );
}

#[test]
fn only_the_owner_can_withdraw() {
    let f = Fixture::strict();
    f.env.mock_all_auths();
    let (id, owner) = funded_account(&f, 100);
    let dest = Address::generate(&f.env);
    let invoke = MockAuthInvoke {
        contract: &f.treasury,
        fn_name: "withdraw",
        args: (
            id,
            f.token.clone(),
            MuxedAddress::from(dest.clone()),
            25_i128,
        )
            .into_val(&f.env),
        sub_invokes: &[],
    };

    for impostor in [f.admin.clone(), dest.clone()] {
        f.env.mock_auths(&[MockAuth {
            address: &impostor,
            invoke: &invoke,
        }]);
        assert!(f.client.try_withdraw(&id, &f.token, &dest, &25).is_err());
    }
    assert_eq!(f.token_client.balance(&dest), 0);

    f.env.mock_auths(&[MockAuth {
        address: &owner,
        invoke: &invoke,
    }]);
    f.client.withdraw(&id, &f.token, &dest, &25);
    assert_eq!(f.token_client.balance(&dest), 25);
}

#[test]
fn withdraw_to_a_muxed_destination_forwards_the_memo_id() {
    let f = Fixture::new();
    let (id, _) = funded_account(&f, 90);
    let exchange = MuxedAddress::new(Address::generate(&f.env), 7_777);
    f.client.withdraw(&id, &f.token, &exchange, &90);
    let rendered = std::format!("{:?}", f.env.events().all().filter_by_contract(&f.token));
    assert!(
        rendered.contains("to_muxed_id") && rendered.contains("7777"),
        "{rendered}"
    );
    assert_eq!(f.token_client.balance(&exchange.address()), 90);
}

#[test]
fn withdraw_event_reports_destination_and_memo() {
    let f = Fixture::new();
    let (id, _) = funded_account(&f, 70);
    let dest_addr = Address::generate(&f.env);
    let dest = MuxedAddress::new(dest_addr.clone(), 5);
    f.client.withdraw(&id, &f.token, &dest, &20);
    assert_eq!(
        f.env.events().all().filter_by_contract(&f.treasury),
        [Withdrawn {
            account_id: id,
            token: f.token.clone(),
            to: dest_addr,
            to_muxed_id: Some(5),
            amount: 20,
            balance: 50,
        }
        .to_xdr(&f.env, &f.treasury)]
    );
}

#[test]
fn balances_are_isolated_per_token() {
    let f = Fixture::new();
    let (id, _) = funded_account(&f, 10);
    let other = f
        .env
        .register_stellar_asset_contract_v2(Address::generate(&f.env))
        .address();
    let dest = Address::generate(&f.env);
    assert_eq!(
        f.client.try_withdraw(&id, &other, &dest, &1),
        Err(Ok(Error::InsufficientBalance))
    );
}

#[test]
fn liability_always_equals_the_sum_of_balances() {
    let f = Fixture::new();
    let ids: [u64; 3] = core::array::from_fn(|_| f.open().0);
    let payer = f.funded(10_000);
    let dest = Address::generate(&f.env);

    let script: [(usize, i128, bool); 7] = [
        (0, 1_000, true),
        (1, 250, true),
        (2, 3, true),
        (0, 400, false),
        (1, 250, false),
        (2, 1, false),
        (0, 99, true),
    ];
    for (who, amount, is_deposit) in script {
        if is_deposit {
            f.client
                .deposit(&payer, &f.token, &f.w_address(ids[who]), &amount);
        } else {
            f.client.withdraw(&ids[who], &f.token, &dest, &amount);
        }
        let sum: i128 = ids.iter().map(|id| f.client.balance_of(id, &f.token)).sum();
        assert_eq!(f.client.liability(&f.token), sum);
        assert_eq!(f.token_client.balance(&f.treasury), sum);
    }
    assert_eq!(f.client.balance_of(&ids[0], &f.token), 699);
}
