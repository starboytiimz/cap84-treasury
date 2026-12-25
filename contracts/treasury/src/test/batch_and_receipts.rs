//! Atomic multi-account CAP-0084 `W...` batch deposits, replay-safe
//! reference-keyed attributions, and multi-token solvency snapshots.

use soroban_sdk::{
    testutils::{
        Address as _, Events as _, Ledger as _, MockAuth, MockAuthInvoke, MuxedAddress as _,
    },
    vec, Address, BytesN, Event, IntoVal, MuxedAddress,
};

use super::Fixture;
use crate::{
    events::{AttributedWithRef, Deposited},
    storage::{MAX_BATCH_SIZE, MAX_TRACKED_TOKENS},
    AttributionReceipt, Error, MuxedDeposit, RefAttributionItem, TokenConfig, TokenSnapshot,
};

fn ref_bytes(env: &soroban_sdk::Env, seed: u8) -> BytesN<32> {
    let mut raw = [0u8; 32];
    for (idx, slot) in raw.iter_mut().enumerate() {
        *slot = seed.wrapping_add((idx as u8).wrapping_mul(17));
    }
    BytesN::from_array(env, &raw)
}

#[test]
fn deposit_batch_credits_multiple_w_sub_accounts_and_preserves_sep41_muxed_ids() {
    let f = Fixture::new();
    let (alice, _) = f.open();
    let (bob, _) = f.open();
    let (carol, _) = f.open();
    let payer = f.funded(2_000);

    let batch = vec![
        &f.env,
        MuxedDeposit {
            to: f.w_address(alice),
            amount: 300,
        },
        MuxedDeposit {
            to: f.w_address(bob),
            amount: 450,
        },
        MuxedDeposit {
            to: f.w_address(alice),
            amount: 125,
        },
        MuxedDeposit {
            to: f.w_address(carol),
            amount: 75,
        },
    ];

    let total = f.client.deposit_batch(&payer, &f.token, &batch);
    let treasury_events = f.env.events().all().filter_by_contract(&f.treasury);
    let token_events = std::format!("{:?}", f.env.events().all().filter_by_contract(&f.token));
    assert_eq!(total, 950);

    // Every leg forwarded its `W...` destination to the SEP-41 token contract.
    assert!(token_events.contains("to_muxed_id"));
    assert_eq!(
        treasury_events,
        [
            Deposited {
                account_id: alice,
                token: f.token.clone(),
                from: payer.clone(),
                amount: 300,
                balance: 300,
            }
            .to_xdr(&f.env, &f.treasury),
            Deposited {
                account_id: bob,
                token: f.token.clone(),
                from: payer.clone(),
                amount: 450,
                balance: 450,
            }
            .to_xdr(&f.env, &f.treasury),
            Deposited {
                account_id: alice,
                token: f.token.clone(),
                from: payer.clone(),
                amount: 125,
                balance: 425,
            }
            .to_xdr(&f.env, &f.treasury),
            Deposited {
                account_id: carol,
                token: f.token.clone(),
                from: payer.clone(),
                amount: 75,
                balance: 75,
            }
            .to_xdr(&f.env, &f.treasury),
        ]
    );

    assert_eq!(f.client.balance_of(&alice, &f.token), 425);
    assert_eq!(f.client.balance_of(&bob, &f.token), 450);
    assert_eq!(f.client.balance_of(&carol, &f.token), 75);
    assert_eq!(f.client.liability(&f.token), 950);
    assert_eq!(f.token_client.balance(&f.treasury), 950);
    assert_eq!(f.token_client.balance(&payer), 1_050);
}

#[test]
fn deposit_batch_validates_routing_policy_bounds_and_auth_before_any_transfer() {
    let f = Fixture::strict();
    f.env.mock_all_auths();
    let (alice, _) = f.open();
    let (frozen, _) = f.open();
    let (closed, _) = f.open();
    f.client.freeze_account(&frozen);
    f.client.close_account(&closed);

    f.client.configure_token(
        &f.token,
        &TokenConfig {
            allowed: true,
            min_deposit: 50,
            max_deposit: 400,
        },
    );

    let payer = f.funded(1_000);

    // Empty and oversized batches.
    assert_eq!(
        f.client.try_deposit_batch(&payer, &f.token, &vec![&f.env]),
        Err(Ok(Error::EmptyBatch))
    );
    let mut oversized = soroban_sdk::Vec::new(&f.env);
    for _ in 0..=MAX_BATCH_SIZE {
        oversized.push_back(MuxedDeposit {
            to: f.w_address(alice),
            amount: 50,
        });
    }
    assert_eq!(
        f.client.try_deposit_batch(&payer, &f.token, &oversized),
        Err(Ok(Error::BatchTooLarge))
    );

    // Second-leg routing & policy violations roll back leg 1 completely.
    for (bad_dest, bad_amt, expected_err) in [
        (MuxedAddress::from(f.treasury.clone()), 100, Error::NotMuxed),
        (
            MuxedAddress::new(f.token.clone(), alice),
            100,
            Error::WrongTreasury,
        ),
        (f.w_address(999), 100, Error::UnknownAccount),
        (f.w_address(frozen), 100, Error::AccountFrozen),
        (f.w_address(closed), 100, Error::AccountClosed),
        (f.w_address(alice), 0, Error::InvalidAmount),
        (f.w_address(alice), 49, Error::DepositBelowMinimum),
        (f.w_address(alice), 401, Error::DepositAboveMaximum),
    ] {
        let legs = vec![
            &f.env,
            MuxedDeposit {
                to: f.w_address(alice),
                amount: 100,
            },
            MuxedDeposit {
                to: bad_dest,
                amount: bad_amt,
            },
        ];
        assert_eq!(
            f.client.try_deposit_batch(&payer, &f.token, &legs),
            Err(Ok(expected_err))
        );
        assert_eq!(f.token_client.balance(&payer), 1_000);
        assert_eq!(f.client.balance_of(&alice, &f.token), 0);
    }

    // Strict auth: payer signature binds exact batch destinations and sub-invokes.
    let w1 = f.w_address(alice);
    let valid_legs = vec![
        &f.env,
        MuxedDeposit {
            to: w1.clone(),
            amount: 100,
        },
        MuxedDeposit {
            to: w1.clone(),
            amount: 150,
        },
    ];
    let stranger = Address::generate(&f.env);
    let auth_tree = MockAuthInvoke {
        contract: &f.treasury,
        fn_name: "deposit_batch",
        args: (payer.clone(), f.token.clone(), valid_legs.clone()).into_val(&f.env),
        sub_invokes: &[
            MockAuthInvoke {
                contract: &f.token,
                fn_name: "transfer",
                args: (payer.clone(), w1.clone(), 100_i128).into_val(&f.env),
                sub_invokes: &[],
            },
            MockAuthInvoke {
                contract: &f.token,
                fn_name: "transfer",
                args: (payer.clone(), w1, 150_i128).into_val(&f.env),
                sub_invokes: &[],
            },
        ],
    };
    f.env.mock_auths(&[MockAuth {
        address: &stranger,
        invoke: &auth_tree,
    }]);
    assert!(f
        .client
        .try_deposit_batch(&payer, &f.token, &valid_legs)
        .is_err());

    f.env.mock_auths(&[MockAuth {
        address: &payer,
        invoke: &auth_tree,
    }]);
    assert_eq!(f.client.deposit_batch(&payer, &f.token, &valid_legs), 250);
    assert_eq!(f.client.balance_of(&alice, &f.token), 250);
}

#[test]
fn attribute_with_ref_and_batch_enforce_at_most_once_idempotency() {
    let f = Fixture::strict();
    f.env.mock_all_auths();
    let (alice, alice_owner) = f.open();
    let (bob, _) = f.open();
    let (frozen, _) = f.open();
    let (closed, _) = f.open();
    f.client.freeze_account(&frozen);
    f.client.close_account(&closed);

    f.env.ledger().with_mut(|li| {
        li.sequence_number = 77_000;
    });

    let payer = f.funded(1_000);
    f.token_client.transfer(&payer, &f.w_address(alice), &500);

    // Zero reference is rejected.
    let zero_ref = BytesN::from_array(&f.env, &[0u8; 32]);
    assert_eq!(
        f.client
            .try_attribute_with_ref(&f.token, &zero_ref, &alice, &100),
        Err(Ok(Error::ZeroAttributionRef))
    );

    // Non-admin cannot attribute with ref.
    let ref1 = ref_bytes(&f.env, 1);
    f.env.mock_auths(&[MockAuth {
        address: &alice_owner,
        invoke: &MockAuthInvoke {
            contract: &f.treasury,
            fn_name: "attribute_with_ref",
            args: (f.token.clone(), ref1.clone(), alice, 120_i128).into_val(&f.env),
            sub_invokes: &[],
        },
    }]);
    assert!(f
        .client
        .try_attribute_with_ref(&f.token, &ref1, &alice, &120)
        .is_err());

    f.env.mock_all_auths();
    assert!(!f.client.is_ref_attributed(&ref1));
    assert_eq!(f.client.attribution_receipt(&ref1), None);

    // First submission succeeds, records receipt, and emits AttributedWithRef.
    assert_eq!(
        f.client.attribute_with_ref(&f.token, &ref1, &alice, &120),
        120
    );
    let single_events = f.env.events().all().filter_by_contract(&f.treasury);
    assert_eq!(
        single_events,
        [AttributedWithRef {
            external_ref: ref1.clone(),
            account_id: alice,
            token: f.token.clone(),
            amount: 120,
            balance: 120,
        }
        .to_xdr(&f.env, &f.treasury)]
    );
    assert!(f.client.is_ref_attributed(&ref1));
    assert_eq!(
        f.client.attribution_receipt(&ref1),
        Some(AttributionReceipt {
            account_id: alice,
            token: f.token.clone(),
            amount: 120,
            attributed_at_ledger: 77_000,
        })
    );

    // Replaying `ref1` fails closed even though plenty of unattributed balance remains!
    assert_eq!(
        f.client
            .try_attribute_with_ref(&f.token, &ref1, &alice, &120),
        Err(Ok(Error::DuplicateAttributionRef))
    );
    assert_eq!(f.client.balance_of(&alice, &f.token), 120);

    // Batch with intra-batch duplicate ref fails atomically without crediting leg 1.
    let ref2 = ref_bytes(&f.env, 2);
    let ref3 = ref_bytes(&f.env, 3);
    let dup_within_batch = vec![
        &f.env,
        RefAttributionItem {
            external_ref: ref2.clone(),
            account_id: alice,
            amount: 50,
        },
        RefAttributionItem {
            external_ref: ref2.clone(),
            account_id: bob,
            amount: 50,
        },
    ];
    assert_eq!(
        f.client
            .try_attribute_batch_with_ref(&f.token, &dup_within_batch),
        Err(Ok(Error::DuplicateAttributionRef))
    );
    assert!(!f.client.is_ref_attributed(&ref2));
    assert_eq!(f.client.balance_of(&alice, &f.token), 120);

    // Batch containing an already-attributed historical ref (`ref1`) also rolls back leg 1.
    let dup_historical = vec![
        &f.env,
        RefAttributionItem {
            external_ref: ref2.clone(),
            account_id: alice,
            amount: 50,
        },
        RefAttributionItem {
            external_ref: ref1.clone(),
            account_id: bob,
            amount: 50,
        },
    ];
    assert_eq!(
        f.client
            .try_attribute_batch_with_ref(&f.token, &dup_historical),
        Err(Ok(Error::DuplicateAttributionRef))
    );
    assert!(!f.client.is_ref_attributed(&ref2));

    // Closed account in batch rolls back completely; frozen account is permitted.
    let closed_batch = vec![
        &f.env,
        RefAttributionItem {
            external_ref: ref2.clone(),
            account_id: closed,
            amount: 30,
        },
    ];
    assert_eq!(
        f.client
            .try_attribute_batch_with_ref(&f.token, &closed_batch),
        Err(Ok(Error::AccountClosed))
    );

    let ref4 = ref_bytes(&f.env, 4);
    let valid_batch = vec![
        &f.env,
        RefAttributionItem {
            external_ref: ref2.clone(),
            account_id: alice,
            amount: 80,
        },
        RefAttributionItem {
            external_ref: ref3.clone(),
            account_id: bob,
            amount: 150,
        },
        RefAttributionItem {
            external_ref: ref4.clone(),
            account_id: frozen,
            amount: 90,
        },
    ];
    assert_eq!(
        f.client.attribute_batch_with_ref(&f.token, &valid_batch),
        320
    );
    assert_eq!(f.client.balance_of(&alice, &f.token), 200);
    assert_eq!(f.client.balance_of(&bob, &f.token), 150);
    assert_eq!(f.client.balance_of(&frozen, &f.token), 90);
    assert_eq!(f.client.unattributed(&f.token), 60);
    assert!(f.client.is_ref_attributed(&ref2));
    assert!(f.client.is_ref_attributed(&ref3));
    assert!(f.client.is_ref_attributed(&ref4));
}

#[test]
fn tracked_tokens_and_token_snapshots_report_live_solvency_and_policy() {
    let f = Fixture::new();
    let (alice, _) = f.open();
    let tok_b = f
        .env
        .register_stellar_asset_contract_v2(Address::generate(&f.env))
        .address();
    let tok_unseen = f
        .env
        .register_stellar_asset_contract_v2(Address::generate(&f.env))
        .address();

    assert_eq!(f.client.tracked_tokens().len(), 0);

    let payer = f.funded(1_000);
    soroban_sdk::token::StellarAssetClient::new(&f.env, &tok_b).mint(&payer, &1_000);

    // Deposit tracks `f.token`; `configure_token` tracks `tok_b`; repeated deposits do not duplicate.
    f.client
        .deposit(&payer, &f.token, &f.w_address(alice), &400);
    f.client
        .deposit(&payer, &f.token, &f.w_address(alice), &100);
    f.token_client.transfer(&payer, &f.w_address(alice), &75);

    f.client.set_allowlist_enabled(&true);
    f.client.configure_token(
        &tok_b,
        &TokenConfig {
            allowed: true,
            min_deposit: 25,
            max_deposit: 800,
        },
    );
    f.client.deposit(&payer, &tok_b, &f.w_address(alice), &200);

    assert_eq!(
        f.client.tracked_tokens(),
        vec![&f.env, f.token.clone(), tok_b.clone()]
    );

    let snaps = f.client.token_snapshots(&vec![
        &f.env,
        f.token.clone(),
        tok_b.clone(),
        tok_unseen.clone(),
    ]);
    assert_eq!(
        snaps,
        vec![
            &f.env,
            TokenSnapshot {
                token: f.token.clone(),
                held: 575,
                liability: 500,
                unattributed: 75,
                // Allowlist mode is now active and `f.token` has no explicit allow entry.
                allowed: false,
                min_deposit: 0,
                max_deposit: 0,
            },
            TokenSnapshot {
                token: tok_b.clone(),
                held: 200,
                liability: 200,
                unattributed: 0,
                allowed: true,
                min_deposit: 25,
                max_deposit: 800,
            },
            TokenSnapshot {
                token: tok_unseen.clone(),
                held: 0,
                liability: 0,
                unattributed: 0,
                allowed: false,
                min_deposit: 0,
                max_deposit: 0,
            },
        ]
    );
    assert_eq!(f.client.token_snapshot(&tok_b), snaps.get(1).unwrap());

    // Enforce MAX_TRACKED_TOKENS bound (2 already tracked -> add 62 more -> 65th rejects).
    for _ in 2..MAX_TRACKED_TOKENS {
        let extra = Address::generate(&f.env);
        f.client.configure_token(
            &extra,
            &TokenConfig {
                allowed: true,
                min_deposit: 0,
                max_deposit: 0,
            },
        );
    }
    assert_eq!(f.client.tracked_tokens().len(), MAX_TRACKED_TOKENS);
    assert_eq!(
        f.client.try_configure_token(
            &Address::generate(&f.env),
            &TokenConfig {
                allowed: true,
                min_deposit: 0,
                max_deposit: 0,
            },
        ),
        Err(Ok(Error::TrackedTokenLimit))
    );
}
