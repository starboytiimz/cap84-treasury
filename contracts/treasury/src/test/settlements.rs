//! Internal CAP-0084 `W...` book settlements, atomic batch attributions,
//! multi-recipient batch withdrawals and multi-token balance queries.

use soroban_sdk::{
    testutils::{Address as _, Events as _, MockAuth, MockAuthInvoke, MuxedAddress as _},
    vec, Address, Event, IntoVal, MuxedAddress,
};

use super::Fixture;
use crate::{
    events::{Attributed, InternalTransferred, Withdrawn},
    storage::MAX_BATCH_SIZE,
    AttributionItem, Error, Payout,
};

#[test]
fn transfer_internal_settles_between_w_addresses_with_zero_token_calls() {
    let f = Fixture::new();
    let (alice, alice_owner) = f.open();
    let (bob, _) = f.open();
    let payer = f.funded(1_000);
    f.client
        .deposit(&payer, &f.token, &f.w_address(alice), &600);
    assert_eq!(f.client.account(&alice).active_token_count, 1);
    assert_eq!(f.client.account(&bob).active_token_count, 0);

    let (alice_bal, bob_bal) =
        f.client
            .transfer_internal(&alice_owner, &alice, &f.token, &f.w_address(bob), &250);
    assert_eq!((alice_bal, bob_bal), (350, 250));

    // Zero external SEP-41 calls occurred during internal settlement.
    assert_eq!(
        f.env.events().all().filter_by_contract(&f.token),
        [],
        "internal transfer must not call external token contract"
    );
    assert_eq!(
        f.env.events().all().filter_by_contract(&f.treasury),
        [InternalTransferred {
            from_account_id: alice,
            to_account_id: bob,
            token: f.token.clone(),
            caller: alice_owner.clone(),
            amount: 250,
            from_balance: 350,
            to_balance: 250,
        }
        .to_xdr(&f.env, &f.treasury)]
    );

    // Total liability and physical token holdings stay invariant.
    assert_eq!(f.client.liability(&f.token), 600);
    assert_eq!(f.token_client.balance(&f.treasury), 600);
    assert_eq!(f.client.account(&alice).active_token_count, 1);
    assert_eq!(f.client.account(&bob).active_token_count, 1);

    // Draining Alice completely via internal transfer drops her active_token_count to 0,
    // allowing her to close her sub-account immediately.
    let (alice_bal, bob_bal) =
        f.client
            .transfer_internal(&alice_owner, &alice, &f.token, &f.w_address(bob), &350);
    assert_eq!((alice_bal, bob_bal), (0, 600));
    assert_eq!(f.client.account(&alice).active_token_count, 0);
    f.client.close_account(&alice);
}

#[test]
fn transfer_internal_supports_delegated_operator_and_enforces_routing_guards() {
    let f = Fixture::strict();
    f.env.mock_all_auths();
    let (alice, alice_owner) = f.open();
    let (bob, _) = f.open();
    let (frozen, _) = f.open();
    let (closed, _) = f.open();
    let operator = Address::generate(&f.env);
    let payer = f.funded(500);

    f.client
        .deposit(&payer, &f.token, &f.w_address(alice), &500);
    f.client.set_operator(&alice, &Some(operator.clone()));
    f.client.freeze_account(&frozen);
    f.client.close_account(&closed);

    // Routing validation errors.
    assert_eq!(
        f.client.try_transfer_internal(
            &alice_owner,
            &alice,
            &f.token,
            &MuxedAddress::from(f.treasury.clone()),
            &10,
        ),
        Err(Ok(Error::NotMuxed))
    );
    assert_eq!(
        f.client.try_transfer_internal(
            &alice_owner,
            &alice,
            &f.token,
            &MuxedAddress::new(f.token.clone(), bob),
            &10,
        ),
        Err(Ok(Error::WrongTreasury))
    );
    assert_eq!(
        f.client
            .try_transfer_internal(&alice_owner, &alice, &f.token, &f.w_address(alice), &10),
        Err(Ok(Error::SelfTransfer))
    );
    assert_eq!(
        f.client
            .try_transfer_internal(&alice_owner, &alice, &f.token, &f.w_address(999), &10),
        Err(Ok(Error::UnknownAccount))
    );
    assert_eq!(
        f.client
            .try_transfer_internal(&alice_owner, &alice, &f.token, &f.w_address(frozen), &10),
        Err(Ok(Error::AccountFrozen))
    );
    assert_eq!(
        f.client
            .try_transfer_internal(&alice_owner, &alice, &f.token, &f.w_address(closed), &10),
        Err(Ok(Error::AccountClosed))
    );
    assert_eq!(
        f.client
            .try_transfer_internal(&alice_owner, &alice, &f.token, &f.w_address(bob), &0),
        Err(Ok(Error::InvalidAmount))
    );
    assert_eq!(
        f.client
            .try_transfer_internal(&alice_owner, &alice, &f.token, &f.w_address(bob), &501),
        Err(Ok(Error::InsufficientBalance))
    );

    // Strict auth: delegated operator signs and settles 125 to Bob.
    let dest = f.w_address(bob);
    f.env.mock_auths(&[MockAuth {
        address: &operator,
        invoke: &MockAuthInvoke {
            contract: &f.treasury,
            fn_name: "transfer_internal",
            args: (
                operator.clone(),
                alice,
                f.token.clone(),
                dest.clone(),
                125_i128,
            )
                .into_val(&f.env),
            sub_invokes: &[],
        },
    }]);
    assert_eq!(
        f.client
            .transfer_internal(&operator, &alice, &f.token, &dest, &125),
        (375, 125)
    );
}

#[test]
fn attribute_batch_credits_multiple_transfers_atomically() {
    let f = Fixture::new();
    let (a, _) = f.open();
    let (b, _) = f.open();
    let (frozen, _) = f.open();
    f.client.freeze_account(&frozen);

    let payer = f.funded(1_000);
    // Simulate four plain SEP-41 transfers landing directly on W... addresses.
    f.token_client.transfer(&payer, &f.w_address(a), &100);
    f.token_client.transfer(&payer, &f.w_address(b), &220);
    f.token_client.transfer(&payer, &f.w_address(a), &45);
    f.token_client.transfer(&payer, &f.w_address(frozen), &35);
    assert_eq!(f.client.unattributed(&f.token), 400);

    let items = vec![
        &f.env,
        AttributionItem {
            account_id: a,
            amount: 100,
        },
        AttributionItem {
            account_id: b,
            amount: 220,
        },
        AttributionItem {
            account_id: a,
            amount: 45,
        },
        AttributionItem {
            account_id: frozen,
            amount: 35,
        },
    ];
    assert_eq!(f.client.attribute_batch(&f.token, &items), 400);
    assert_eq!(f.env.auths()[0].0, f.admin);

    assert_eq!(
        f.env.events().all().filter_by_contract(&f.treasury),
        [
            Attributed {
                account_id: a,
                token: f.token.clone(),
                amount: 100,
                balance: 100,
            }
            .to_xdr(&f.env, &f.treasury),
            Attributed {
                account_id: b,
                token: f.token.clone(),
                amount: 220,
                balance: 220,
            }
            .to_xdr(&f.env, &f.treasury),
            Attributed {
                account_id: a,
                token: f.token.clone(),
                amount: 45,
                balance: 145,
            }
            .to_xdr(&f.env, &f.treasury),
            Attributed {
                account_id: frozen,
                token: f.token.clone(),
                amount: 35,
                balance: 35,
            }
            .to_xdr(&f.env, &f.treasury),
        ]
    );
    assert_eq!(f.client.balance_of(&a, &f.token), 145);
    assert_eq!(f.client.balance_of(&b, &f.token), 220);
    assert_eq!(f.client.balance_of(&frozen, &f.token), 35);
    assert_eq!(f.client.liability(&f.token), 400);
    assert_eq!(f.client.unattributed(&f.token), 0);
}

#[test]
fn attribute_batch_rolls_back_completely_when_any_item_fails() {
    let f = Fixture::new();
    let (a, _) = f.open();
    let (closed, _) = f.open();
    f.client.close_account(&closed);

    let payer = f.funded(100);
    f.token_client.transfer(&payer, &f.w_address(a), &100);

    // Empty batch and oversized batch.
    assert_eq!(
        f.client.try_attribute_batch(&f.token, &vec![&f.env]),
        Err(Ok(Error::EmptyBatch))
    );
    let mut oversized = soroban_sdk::Vec::new(&f.env);
    for _ in 0..=MAX_BATCH_SIZE {
        oversized.push_back(AttributionItem {
            account_id: a,
            amount: 1,
        });
    }
    assert_eq!(
        f.client.try_attribute_batch(&f.token, &oversized),
        Err(Ok(Error::BatchTooLarge))
    );

    // Exceeding unattributed on the final item leaves account `a` at 0.
    let over = vec![
        &f.env,
        AttributionItem {
            account_id: a,
            amount: 60,
        },
        AttributionItem {
            account_id: a,
            amount: 41,
        },
    ];
    assert_eq!(
        f.client.try_attribute_batch(&f.token, &over),
        Err(Ok(Error::InsufficientUnattributed))
    );
    assert_eq!(f.client.balance_of(&a, &f.token), 0);

    // Targeting a closed account in the second item also rolls back item 1.
    let hit_closed = vec![
        &f.env,
        AttributionItem {
            account_id: a,
            amount: 50,
        },
        AttributionItem {
            account_id: closed,
            amount: 10,
        },
    ];
    assert_eq!(
        f.client.try_attribute_batch(&f.token, &hit_closed),
        Err(Ok(Error::AccountClosed))
    );
    assert_eq!(f.client.balance_of(&a, &f.token), 0);

    // Overflowing sum check.
    let overflow = vec![
        &f.env,
        AttributionItem {
            account_id: a,
            amount: i128::MAX,
        },
        AttributionItem {
            account_id: a,
            amount: 1,
        },
    ];
    assert_eq!(
        f.client.try_attribute_batch(&f.token, &overflow),
        Err(Ok(Error::ArithmeticOverflow))
    );
}

#[test]
fn withdraw_batch_disburses_plain_and_muxed_legs_and_preserves_memos() {
    let f = Fixture::new();
    let (id, _) = f.open();
    let operator = Address::generate(&f.env);
    f.client.set_operator(&id, &Some(operator.clone()));

    let payer = f.funded(1_000);
    f.client.deposit(&payer, &f.token, &f.w_address(id), &1_000);

    let plain_dest = Address::generate(&f.env);
    let exchange_base = Address::generate(&f.env);
    let muxed_exchange = MuxedAddress::new(exchange_base.clone(), 88_001);
    let external_contract = Address::generate(&f.env);
    let muxed_contract = MuxedAddress::new(external_contract.clone(), 42);

    let payouts = vec![
        &f.env,
        Payout {
            to: MuxedAddress::from(plain_dest.clone()),
            amount: 200,
        },
        Payout {
            to: muxed_exchange,
            amount: 350,
        },
        Payout {
            to: muxed_contract,
            amount: 150,
        },
    ];

    let remaining = f.client.withdraw_batch(&operator, &id, &f.token, &payouts);
    // Capture events before subsequent top-level view calls clear the call frame.
    let treasury_events = f.env.events().all().filter_by_contract(&f.treasury);
    let token_events_rendered =
        std::format!("{:?}", f.env.events().all().filter_by_contract(&f.token));
    assert_eq!(remaining, 300);

    assert!(
        token_events_rendered.contains("88001") && token_events_rendered.contains("42"),
        "SEP-41 transfer events must preserve muxed ids: {token_events_rendered}"
    );
    assert_eq!(f.token_client.balance(&plain_dest), 200);
    assert_eq!(f.token_client.balance(&exchange_base), 350);
    assert_eq!(f.token_client.balance(&external_contract), 150);
    assert_eq!(f.client.balance_of(&id, &f.token), 300);
    assert_eq!(f.client.liability(&f.token), 300);

    assert_eq!(
        treasury_events,
        [
            Withdrawn {
                account_id: id,
                token: f.token.clone(),
                to: plain_dest,
                to_muxed_id: None,
                amount: 200,
                balance: 800,
            }
            .to_xdr(&f.env, &f.treasury),
            Withdrawn {
                account_id: id,
                token: f.token.clone(),
                to: exchange_base,
                to_muxed_id: Some(88_001),
                amount: 350,
                balance: 450,
            }
            .to_xdr(&f.env, &f.treasury),
            Withdrawn {
                account_id: id,
                token: f.token.clone(),
                to: external_contract,
                to_muxed_id: Some(42),
                amount: 150,
                balance: 300,
            }
            .to_xdr(&f.env, &f.treasury),
        ]
    );
}

#[test]
fn withdraw_batch_rejects_overdraw_and_malformed_batches_without_partial_transfers() {
    let f = Fixture::new();
    let (id, owner) = f.open();
    let payer = f.funded(100);
    f.client.deposit(&payer, &f.token, &f.w_address(id), &100);

    let d1 = Address::generate(&f.env);
    let d2 = Address::generate(&f.env);

    assert_eq!(
        f.client
            .try_withdraw_batch(&owner, &id, &f.token, &vec![&f.env]),
        Err(Ok(Error::EmptyBatch))
    );

    let overdraw = vec![
        &f.env,
        Payout {
            to: MuxedAddress::from(d1.clone()),
            amount: 80,
        },
        Payout {
            to: MuxedAddress::from(d2.clone()),
            amount: 21,
        },
    ];
    assert_eq!(
        f.client
            .try_withdraw_batch(&owner, &id, &f.token, &overdraw),
        Err(Ok(Error::InsufficientBalance))
    );
    assert_eq!(f.token_client.balance(&d1), 0);
    assert_eq!(f.token_client.balance(&d2), 0);
    assert_eq!(f.client.balance_of(&id, &f.token), 100);

    let bad_leg = vec![
        &f.env,
        Payout {
            to: MuxedAddress::from(d1.clone()),
            amount: 10,
        },
        Payout {
            to: MuxedAddress::from(d2),
            amount: 0,
        },
    ];
    assert_eq!(
        f.client.try_withdraw_batch(&owner, &id, &f.token, &bad_leg),
        Err(Ok(Error::InvalidAmount))
    );
    assert_eq!(f.token_client.balance(&d1), 0);
}

#[test]
fn balances_of_returns_aligned_multi_token_vector() {
    let f = Fixture::new();
    let (id, _) = f.open();
    let tok_b = f
        .env
        .register_stellar_asset_contract_v2(Address::generate(&f.env))
        .address();
    let tok_c = f
        .env
        .register_stellar_asset_contract_v2(Address::generate(&f.env))
        .address();

    let payer = f.funded(90);
    soroban_sdk::token::StellarAssetClient::new(&f.env, &tok_c).mint(&payer, &7);
    f.client.deposit(&payer, &f.token, &f.w_address(id), &90);
    f.client.deposit(&payer, &tok_c, &f.w_address(id), &7);

    let query = vec![&f.env, f.token.clone(), tok_b, tok_c];
    assert_eq!(f.client.balances_of(&id, &query), vec![&f.env, 90, 0, 7]);
    assert_eq!(
        f.client.try_balances_of(&999, &query),
        Err(Ok(Error::UnknownAccount))
    );
    assert_eq!(
        f.client.try_balances_of(&id, &vec![&f.env]),
        Err(Ok(Error::EmptyBatch))
    );
}
