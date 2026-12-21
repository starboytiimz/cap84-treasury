use soroban_sdk::{
    testutils::{Address as _, Events as _, MockAuth, MockAuthInvoke, MuxedAddress as _},
    Address, Event, IntoVal, MuxedAddress,
};

use super::Fixture;
use crate::{events::Deposited, Error};

#[test]
fn deposit_credits_the_routed_sub_account() {
    let f = Fixture::new();
    let (alice, _) = f.open();
    let (bob, _) = f.open();
    let payer = f.funded(1_000);

    assert_eq!(
        f.client
            .deposit(&payer, &f.token, &f.w_address(alice), &300),
        300
    );
    assert_eq!(
        f.client.deposit(&payer, &f.token, &f.w_address(bob), &50),
        50
    );
    assert_eq!(
        f.client.deposit(&payer, &f.token, &f.w_address(alice), &20),
        320
    );

    assert_eq!(f.client.balance_of(&alice, &f.token), 320);
    assert_eq!(f.client.balance_of(&bob, &f.token), 50);
    assert_eq!(f.client.liability(&f.token), 370);
    assert_eq!(f.token_client.balance(&f.treasury), 370);
    assert_eq!(f.token_client.balance(&payer), 630);
    assert_eq!(f.client.unattributed(&f.token), 0);
}

#[test]
fn deposits_in_distinct_tokens_do_not_mix() {
    let f = Fixture::new();
    let (id, _) = f.open();
    let other = f
        .env
        .register_stellar_asset_contract_v2(Address::generate(&f.env))
        .address();
    let payer = f.funded(100);
    soroban_sdk::token::StellarAssetClient::new(&f.env, &other).mint(&payer, &100);

    f.client.deposit(&payer, &f.token, &f.w_address(id), &60);
    f.client.deposit(&payer, &other, &f.w_address(id), &7);

    assert_eq!(f.client.balance_of(&id, &f.token), 60);
    assert_eq!(f.client.balance_of(&id, &other), 7);
    assert_eq!(f.client.liability(&f.token), 60);
    assert_eq!(f.client.liability(&other), 7);
}

#[test]
fn deposit_event_carries_routing_id() {
    let f = Fixture::new();
    let (id, _) = f.open();
    let payer = f.funded(500);
    f.client.deposit(&payer, &f.token, &f.w_address(id), &125);
    assert_eq!(
        f.env.events().all().filter_by_contract(&f.treasury),
        [Deposited {
            account_id: id,
            token: f.token.clone(),
            from: payer,
            amount: 125,
            balance: 125,
        }
        .to_xdr(&f.env, &f.treasury)]
    );
}

#[test]
fn token_transfer_event_keeps_the_muxed_id() {
    // The deposit forwards the W... destination, so indexers reading only the
    // token's own event still recover the routing id.
    let f = Fixture::new();
    let (id, _) = f.open();
    let payer = f.funded(10);
    f.client.deposit(&payer, &f.token, &f.w_address(id), &10);
    let token_events = f.env.events().all().filter_by_contract(&f.token);
    let rendered = std::format!("{token_events:?}");
    assert!(
        rendered.contains("to_muxed_id"),
        "token event lacks to_muxed_id: {rendered}"
    );
    assert!(rendered.contains(&std::format!("{id}")));
}

#[test]
fn plain_address_destination_is_rejected_as_not_muxed() {
    let f = Fixture::new();
    f.open();
    let payer = f.funded(100);
    let plain = MuxedAddress::from(f.treasury.clone());
    assert_eq!(
        f.client.try_deposit(&payer, &f.token, &plain, &10),
        Err(Ok(Error::NotMuxed))
    );
    assert_eq!(f.token_client.balance(&payer), 100);
    assert_eq!(f.client.liability(&f.token), 0);
}

#[test]
fn muxed_account_destination_is_rejected_as_wrong_treasury() {
    // An `M...` carries an id but its address part is a G... account.
    let f = Fixture::new();
    let (id, _) = f.open();
    let payer = f.funded(100);
    let m_address = MuxedAddress::new(Address::generate(&f.env), id);
    assert_eq!(
        f.client.try_deposit(&payer, &f.token, &m_address, &10),
        Err(Ok(Error::WrongTreasury))
    );
}

#[test]
fn w_address_of_another_contract_is_rejected() {
    let f = Fixture::new();
    let (id, _) = f.open();
    let payer = f.funded(100);
    let elsewhere = MuxedAddress::new(f.token.clone(), id);
    assert_eq!(
        f.client.try_deposit(&payer, &f.token, &elsewhere, &10),
        Err(Ok(Error::WrongTreasury))
    );
}

#[test]
fn unregistered_routing_id_is_rejected_and_funds_stay_put() {
    let f = Fixture::new();
    f.open();
    let payer = f.funded(100);
    for id in [0_u64, 2, u64::MAX] {
        assert_eq!(
            f.client
                .try_deposit(&payer, &f.token, &f.w_address(id), &10),
            Err(Ok(Error::UnknownAccount)),
            "id {id}"
        );
    }
    assert_eq!(f.token_client.balance(&payer), 100);
    assert_eq!(f.token_client.balance(&f.treasury), 0);
}

#[test]
fn non_positive_amounts_are_rejected() {
    let f = Fixture::new();
    let (id, _) = f.open();
    let payer = f.funded(100);
    for amount in [0_i128, -1, i128::MIN] {
        assert_eq!(
            f.client
                .try_deposit(&payer, &f.token, &f.w_address(id), &amount),
            Err(Ok(Error::InvalidAmount))
        );
    }
}

#[test]
fn insufficient_token_balance_aborts_without_crediting() {
    let f = Fixture::new();
    let (id, _) = f.open();
    let payer = f.funded(5);
    assert!(f
        .client
        .try_deposit(&payer, &f.token, &f.w_address(id), &6)
        .is_err());
    assert_eq!(f.client.balance_of(&id, &f.token), 0);
    assert_eq!(f.token_client.balance(&payer), 5);
}

#[test]
fn deposit_requires_exactly_the_payers_authorisation() {
    let f = Fixture::strict();
    let (id, _) = {
        f.env.mock_all_auths();
        f.open()
    };
    let payer = f.funded(100);
    let dest = f.w_address(id);

    let transfer_args = (payer.clone(), dest.clone(), 40_i128).into_val(&f.env);
    let invoke = MockAuthInvoke {
        contract: &f.treasury,
        fn_name: "deposit",
        args: (payer.clone(), f.token.clone(), dest.clone(), 40_i128).into_val(&f.env),
        sub_invokes: &[MockAuthInvoke {
            contract: &f.token,
            fn_name: "transfer",
            args: transfer_args,
            sub_invokes: &[],
        }],
    };

    // A stranger's signature is not enough.
    let stranger = Address::generate(&f.env);
    f.env.mock_auths(&[MockAuth {
        address: &stranger,
        invoke: &invoke,
    }]);
    assert!(f.client.try_deposit(&payer, &f.token, &dest, &40).is_err());
    assert_eq!(f.client.balance_of(&id, &f.token), 0);

    // The payer's is.
    f.env.mock_auths(&[MockAuth {
        address: &payer,
        invoke: &invoke,
    }]);
    f.client.deposit(&payer, &f.token, &dest, &40);
    assert_eq!(f.client.balance_of(&id, &f.token), 40);
}

#[test]
fn deposit_to_an_id_after_ownership_transfer_still_credits_the_account() {
    let f = Fixture::new();
    let (id, _) = f.open();
    f.client.transfer_account(&id, &Address::generate(&f.env));
    let payer = f.funded(30);
    f.client.deposit(&payer, &f.token, &f.w_address(id), &30);
    assert_eq!(f.client.balance_of(&id, &f.token), 30);
}

#[test]
fn direct_w_transfer_is_unattributed_until_the_admin_claims_it() {
    let f = Fixture::new();
    let (id, _) = f.open();
    let payer = f.funded(200);
    // Plain SEP-41 transfer to the W...: no treasury code runs.
    f.token_client.transfer(&payer, &f.w_address(id), &80);
    assert_eq!(f.client.balance_of(&id, &f.token), 0);
    assert_eq!(f.client.unattributed(&f.token), 80);

    assert_eq!(f.client.attribute(&f.token, &id, &50), 50);
    assert_eq!(f.env.auths()[0].0, f.admin);
    assert_eq!(f.client.unattributed(&f.token), 30);
    assert_eq!(f.client.liability(&f.token), 50);
}

#[test]
fn attribute_cannot_exceed_the_unattributed_balance() {
    let f = Fixture::new();
    let (id, _) = f.open();
    let (other, _) = f.open();
    let payer = f.funded(200);
    f.client
        .deposit(&payer, &f.token, &f.w_address(other), &100); // attributed
    f.token_client.transfer(&payer, &f.w_address(id), &25); // not attributed

    assert_eq!(
        f.client.try_attribute(&f.token, &id, &26),
        Err(Ok(Error::InsufficientUnattributed))
    );
    // The 100 already owed to `other` can never be re-attributed.
    assert_eq!(f.client.attribute(&f.token, &id, &25), 25);
    assert_eq!(
        f.client.try_attribute(&f.token, &id, &1),
        Err(Ok(Error::InsufficientUnattributed))
    );
}

#[test]
fn attribute_validates_amount_and_account() {
    let f = Fixture::new();
    let (id, _) = f.open();
    let payer = f.funded(10);
    f.token_client.transfer(&payer, &f.w_address(id), &10);
    assert_eq!(
        f.client.try_attribute(&f.token, &id, &0),
        Err(Ok(Error::InvalidAmount))
    );
    assert_eq!(
        f.client.try_attribute(&f.token, &77, &1),
        Err(Ok(Error::UnknownAccount))
    );
}

#[test]
fn attribute_is_admin_only() {
    let f = Fixture::strict();
    f.env.mock_all_auths();
    let (id, owner) = f.open();
    let payer = f.funded(10);
    f.token_client.transfer(&payer, &f.w_address(id), &10);

    let invoke = MockAuthInvoke {
        contract: &f.treasury,
        fn_name: "attribute",
        args: (f.token.clone(), id, 10_i128).into_val(&f.env),
        sub_invokes: &[],
    };
    f.env.mock_auths(&[MockAuth {
        address: &owner,
        invoke: &invoke,
    }]);
    assert!(f.client.try_attribute(&f.token, &id, &10).is_err());
    f.env.mock_auths(&[MockAuth {
        address: &f.admin,
        invoke: &invoke,
    }]);
    assert_eq!(f.client.attribute(&f.token, &id, &10), 10);
}
