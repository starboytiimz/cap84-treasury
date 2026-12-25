//! Outbound CAP-0084 / SEP-23 payout destination allowlist and delegated
//! operator per-operation token spend limits.

use soroban_sdk::{
    testutils::{Address as _, Events as _, MockAuth, MockAuthInvoke, MuxedAddress as _},
    vec, Address, Event, IntoVal, MuxedAddress,
};

use super::Fixture;
use crate::{
    events::{
        AccountStatusChanged, AccountTransferred, OperatorSpendLimitUpdated, OperatorUpdated,
        PayoutAllowlistModeChanged, PayoutDestinationAdded, PayoutDestinationRemoved,
        PayoutDestinationsCleared,
    },
    storage::MAX_PAYOUT_DESTINATIONS,
    Error, Payout, PayoutTarget,
};

#[test]
fn payout_allowlist_pins_exact_muxed_id_and_blocks_memo_hijacking() {
    let f = Fixture::new();
    let (alice, alice_owner) = f.open();
    let (partner_sub, _) = f.open();
    let (other_sub, _) = f.open();
    let operator = Address::generate(&f.env);
    f.client.set_operator(&alice, &Some(operator.clone()));

    let payer = f.funded(2_000);
    f.client
        .deposit(&payer, &f.token, &f.w_address(alice), &2_000);

    // Three distinct outbound target shapes:
    // 1. Plain unmuxed cold wallet `G...`
    // 2. Custodial exchange `M...` (`exchange_base`, memo `44_001`)
    // 3. Internal sibling CAP-0084 `W...` (`f.treasury`, `partner_sub`)
    let cold_wallet = Address::generate(&f.env);
    let exchange_base = Address::generate(&f.env);
    let approved_exchange = MuxedAddress::new(exchange_base.clone(), 44_001);
    let hijacked_exchange = MuxedAddress::new(exchange_base.clone(), 99_999);
    let unmuxed_exchange = MuxedAddress::from(exchange_base.clone());
    let approved_internal = f.w_address(partner_sub);

    assert!(!f.client.is_payout_allowlist_enabled(&alice));
    assert!(f
        .client
        .is_payout_destination_allowed(&alice, &hijacked_exchange));

    assert_eq!(f.client.add_payout_destination(&alice, &cold_wallet), 1);
    assert_eq!(
        f.env.events().all().filter_by_contract(&f.treasury),
        [PayoutDestinationAdded {
            account_id: alice,
            address: cold_wallet.clone(),
            muxed_id: None,
        }
        .to_xdr(&f.env, &f.treasury)]
    );
    assert_eq!(
        f.client.add_payout_destination(&alice, &approved_exchange),
        2
    );
    assert_eq!(
        f.client.add_payout_destination(&alice, &approved_internal),
        3
    );

    f.client.set_payout_allowlist_enabled(&alice, &true);
    assert_eq!(
        f.env.events().all().filter_by_contract(&f.treasury),
        [PayoutAllowlistModeChanged {
            account_id: alice,
            enabled: true,
        }
        .to_xdr(&f.env, &f.treasury)]
    );
    assert!(f.client.is_payout_allowlist_enabled(&alice));

    assert_eq!(
        f.client.payout_destinations(&alice),
        vec![
            &f.env,
            PayoutTarget {
                address: cold_wallet.clone(),
                muxed_id: None,
            },
            PayoutTarget {
                address: exchange_base.clone(),
                muxed_id: Some(44_001),
            },
            PayoutTarget {
                address: f.treasury.clone(),
                muxed_id: Some(partner_sub),
            },
        ]
    );

    // Memo-swap attacks against the shared exchange base address fail across
    // `withdraw`, `withdraw_as`, and `withdraw_batch`.
    assert!(!f
        .client
        .is_payout_destination_allowed(&alice, &hijacked_exchange));
    assert!(!f
        .client
        .is_payout_destination_allowed(&alice, &unmuxed_exchange));
    assert_eq!(
        f.client
            .try_withdraw(&alice, &f.token, &hijacked_exchange, &50),
        Err(Ok(Error::PayoutDestinationNotAllowed))
    );
    assert_eq!(
        f.client
            .try_withdraw_as(&operator, &alice, &f.token, &hijacked_exchange, &50),
        Err(Ok(Error::PayoutDestinationNotAllowed))
    );
    assert_eq!(
        f.client
            .try_withdraw_as(&operator, &alice, &f.token, &unmuxed_exchange, &50),
        Err(Ok(Error::PayoutDestinationNotAllowed))
    );

    // Adding a muxed ID onto a plain cold wallet is also rejected (`Some(1) != None`).
    let spoofed_cold_muxed = MuxedAddress::new(cold_wallet.clone(), 1);
    assert_eq!(
        f.client
            .try_withdraw_as(&operator, &alice, &f.token, &spoofed_cold_muxed, &50),
        Err(Ok(Error::PayoutDestinationNotAllowed))
    );

    // Internal settlement to a non-allowlisted sibling sub-account is blocked.
    assert_eq!(
        f.client
            .try_transfer_internal(&operator, &alice, &f.token, &f.w_address(other_sub), &100),
        Err(Ok(Error::PayoutDestinationNotAllowed))
    );

    // A batch with one unauthorized leg rolls back before any balance or token moves.
    let mixed_batch = vec![
        &f.env,
        Payout {
            to: MuxedAddress::from(cold_wallet.clone()),
            amount: 100,
        },
        Payout {
            to: hijacked_exchange,
            amount: 100,
        },
    ];
    assert_eq!(
        f.client
            .try_withdraw_batch(&operator, &alice, &f.token, &mixed_batch),
        Err(Ok(Error::PayoutDestinationNotAllowed))
    );
    assert_eq!(f.token_client.balance(&cold_wallet), 0);
    assert_eq!(f.client.balance_of(&alice, &f.token), 2_000);

    // Exact approved targets succeed across all outbound entry points.
    assert_eq!(
        f.client
            .withdraw(&alice, &f.token, &approved_exchange, &300),
        1_700
    );
    assert_eq!(
        f.client
            .withdraw_as(&operator, &alice, &f.token, &cold_wallet, &200),
        1_500
    );
    assert_eq!(
        f.client
            .transfer_internal(&operator, &alice, &f.token, &approved_internal, &400),
        (1_100, 400)
    );
    let valid_batch = vec![
        &f.env,
        Payout {
            to: MuxedAddress::from(cold_wallet.clone()),
            amount: 100,
        },
        Payout {
            to: approved_exchange,
            amount: 250,
        },
    ];
    assert_eq!(
        f.client
            .withdraw_batch(&alice_owner, &alice, &f.token, &valid_batch),
        750
    );
    assert_eq!(f.token_client.balance(&cold_wallet), 300);
    assert_eq!(f.token_client.balance(&exchange_base), 550);
    assert_eq!(f.client.balance_of(&partner_sub, &f.token), 400);
}

#[test]
fn payout_allowlist_validates_targets_duplicates_capacity_and_removals() {
    let f = Fixture::new();
    let (id, _) = f.open();

    // Self-referential or unmuxed/zero-id treasury destinations are rejected.
    assert_eq!(
        f.client
            .try_add_payout_destination(&id, &MuxedAddress::from(f.treasury.clone())),
        Err(Ok(Error::NotMuxed))
    );
    assert_eq!(
        f.client.try_add_payout_destination(&id, &f.w_address(0)),
        Err(Ok(Error::UnknownAccount))
    );
    assert_eq!(
        f.client.try_add_payout_destination(&id, &f.w_address(id)),
        Err(Ok(Error::SelfTransfer))
    );

    // Same base address with distinct muxed IDs are distinct entries; exact
    // duplicate `(address, muxed_id)` is rejected.
    let custodial = Address::generate(&f.env);
    let m1 = MuxedAddress::new(custodial.clone(), 1);
    let m2 = MuxedAddress::new(custodial.clone(), 2);
    assert_eq!(f.client.add_payout_destination(&id, &m1), 1);
    assert_eq!(
        f.client.try_add_payout_destination(&id, &m1),
        Err(Ok(Error::DuplicatePayoutDestination))
    );
    assert_eq!(f.client.add_payout_destination(&id, &m2), 2);

    // Remove m1; removing again yields PayoutDestinationNotFound.
    assert_eq!(f.client.remove_payout_destination(&id, &m1), 1);
    assert_eq!(
        f.env.events().all().filter_by_contract(&f.treasury),
        [PayoutDestinationRemoved {
            account_id: id,
            address: custodial,
            muxed_id: Some(1),
        }
        .to_xdr(&f.env, &f.treasury)]
    );
    assert_eq!(
        f.client.try_remove_payout_destination(&id, &m1),
        Err(Ok(Error::PayoutDestinationNotFound))
    );

    // Fill up to MAX_PAYOUT_DESTINATIONS (already 1 item present).
    for idx in 1..MAX_PAYOUT_DESTINATIONS {
        let count = f
            .client
            .add_payout_destination(&id, &Address::generate(&f.env));
        assert_eq!(count, idx + 1);
    }
    assert_eq!(
        f.client
            .try_add_payout_destination(&id, &Address::generate(&f.env)),
        Err(Ok(Error::PayoutDestinationLimit))
    );

    // Clear removes all 32 entries in one call; second clear returns 0.
    assert_eq!(
        f.client.clear_payout_destinations(&id),
        MAX_PAYOUT_DESTINATIONS
    );
    assert_eq!(
        f.env.events().all().filter_by_contract(&f.treasury),
        [PayoutDestinationsCleared {
            account_id: id,
            removed_count: MAX_PAYOUT_DESTINATIONS,
        }
        .to_xdr(&f.env, &f.treasury)]
    );
    assert_eq!(f.client.payout_destinations(&id).len(), 0);
    assert_eq!(f.client.clear_payout_destinations(&id), 0);
}

#[test]
fn transfer_and_close_account_reset_payout_allowlist_and_clear_entries() {
    let f = Fixture::new();
    let (id, prev_owner) = f.open();
    let operator = Address::generate(&f.env);
    let old_dest = Address::generate(&f.env);
    let new_owner = Address::generate(&f.env);

    f.client.set_operator(&id, &Some(operator));
    f.client.add_payout_destination(&id, &old_dest);
    f.client.set_payout_allowlist_enabled(&id, &true);

    // Handover resets operator, disables old owner's allowlist, and wipes old destinations.
    f.client.transfer_account(&id, &new_owner);
    let handover_events = f.env.events().all().filter_by_contract(&f.treasury);
    assert_eq!(
        handover_events,
        [
            OperatorUpdated {
                account_id: id,
                operator: None,
            }
            .to_xdr(&f.env, &f.treasury),
            PayoutAllowlistModeChanged {
                account_id: id,
                enabled: false,
            }
            .to_xdr(&f.env, &f.treasury),
            PayoutDestinationsCleared {
                account_id: id,
                removed_count: 1,
            }
            .to_xdr(&f.env, &f.treasury),
            AccountTransferred {
                account_id: id,
                previous_owner: prev_owner,
                new_owner: new_owner.clone(),
            }
            .to_xdr(&f.env, &f.treasury),
        ]
    );
    assert!(!f.client.is_payout_allowlist_enabled(&id));
    assert_eq!(f.client.payout_destinations(&id).len(), 0);

    // Re-enable under `new_owner`, then close the empty sub-account: cleanup fires again.
    f.client
        .add_payout_destination(&id, &Address::generate(&f.env));
    f.client
        .add_payout_destination(&id, &Address::generate(&f.env));
    f.client.set_payout_allowlist_enabled(&id, &true);
    f.client.close_account(&id);

    let close_events = f.env.events().all().filter_by_contract(&f.treasury);
    assert_eq!(
        close_events,
        [
            PayoutAllowlistModeChanged {
                account_id: id,
                enabled: false,
            }
            .to_xdr(&f.env, &f.treasury),
            PayoutDestinationsCleared {
                account_id: id,
                removed_count: 2,
            }
            .to_xdr(&f.env, &f.treasury),
            AccountStatusChanged {
                account_id: id,
                status: crate::AccountStatus::Closed,
                actor: new_owner,
            }
            .to_xdr(&f.env, &f.treasury),
        ]
    );
}

#[test]
fn operator_spend_limit_caps_operator_per_token_while_owner_stays_unrestricted() {
    let f = Fixture::strict();
    f.env.mock_all_auths();
    let (alice, alice_owner) = f.open();
    let (bob, _) = f.open();
    let operator = Address::generate(&f.env);
    let tok_b = f
        .env
        .register_stellar_asset_contract_v2(Address::generate(&f.env))
        .address();

    let payer = f.funded(5_000);
    soroban_sdk::token::StellarAssetClient::new(&f.env, &tok_b).mint(&payer, &5_000);
    f.client
        .deposit(&payer, &f.token, &f.w_address(alice), &2_000);
    f.client
        .deposit(&payer, &tok_b, &f.w_address(alice), &2_000);
    f.client.set_operator(&alice, &Some(operator.clone()));

    assert_eq!(f.client.operator_spend_limit(&alice, &f.token), 0);
    assert_eq!(
        f.client.try_set_operator_spend_limit(&alice, &f.token, &-1),
        Err(Ok(Error::InvalidSpendLimit))
    );

    f.client.set_operator_spend_limit(&alice, &f.token, &250);
    assert_eq!(
        f.env.events().all().filter_by_contract(&f.treasury),
        [OperatorSpendLimitUpdated {
            account_id: alice,
            token: f.token.clone(),
            max_per_op: 250,
        }
        .to_xdr(&f.env, &f.treasury)]
    );
    assert_eq!(f.client.operator_spend_limit(&alice, &f.token), 250);

    let sink = Address::generate(&f.env);
    // Operator cannot exceed 250 in `withdraw_as`, `withdraw_batch` (cumulative!), or `transfer_internal`.
    assert_eq!(
        f.client
            .try_withdraw_as(&operator, &alice, &f.token, &sink, &251),
        Err(Ok(Error::OperatorSpendLimitExceeded))
    );
    let batch_251 = vec![
        &f.env,
        Payout {
            to: MuxedAddress::from(sink.clone()),
            amount: 150,
        },
        Payout {
            to: MuxedAddress::from(sink.clone()),
            amount: 101,
        },
    ];
    assert_eq!(
        f.client
            .try_withdraw_batch(&operator, &alice, &f.token, &batch_251),
        Err(Ok(Error::OperatorSpendLimitExceeded))
    );
    assert_eq!(
        f.client
            .try_transfer_internal(&operator, &alice, &f.token, &f.w_address(bob), &251),
        Err(Ok(Error::OperatorSpendLimitExceeded))
    );

    // Operator succeeds right at the 250 boundary, and is uncapped on `tok_b` (`limit == 0`).
    assert_eq!(
        f.client
            .withdraw_as(&operator, &alice, &f.token, &sink, &250),
        1_750
    );
    assert_eq!(
        f.client
            .transfer_internal(&operator, &alice, &f.token, &f.w_address(bob), &250),
        (1_500, 250)
    );
    assert_eq!(
        f.client
            .withdraw_as(&operator, &alice, &tok_b, &sink, &1_200),
        800
    );

    // Cold owner is never subject to the hot-operator ceiling, even via `withdraw_as` or `withdraw_batch`.
    assert_eq!(
        f.client
            .withdraw_as(&alice_owner, &alice, &f.token, &sink, &600),
        900
    );

    // Delegated operator cannot alter its own spend limit or payout allowlist (strict MockAuth check).
    f.env.mock_auths(&[MockAuth {
        address: &operator,
        invoke: &MockAuthInvoke {
            contract: &f.treasury,
            fn_name: "set_operator_spend_limit",
            args: (alice, f.token.clone(), 0_i128).into_val(&f.env),
            sub_invokes: &[],
        },
    }]);
    assert!(f
        .client
        .try_set_operator_spend_limit(&alice, &f.token, &0)
        .is_err());

    f.env.mock_auths(&[MockAuth {
        address: &operator,
        invoke: &MockAuthInvoke {
            contract: &f.treasury,
            fn_name: "add_payout_destination",
            args: (alice, MuxedAddress::from(sink.clone())).into_val(&f.env),
            sub_invokes: &[],
        },
    }]);
    assert!(f.client.try_add_payout_destination(&alice, &sink).is_err());

    // Owner setting `0` clears the cap so the operator can disburse larger amounts again.
    f.env.mock_all_auths();
    f.client.set_operator_spend_limit(&alice, &f.token, &0);
    assert_eq!(f.client.operator_spend_limit(&alice, &f.token), 0);
    assert_eq!(
        f.client
            .withdraw_as(&operator, &alice, &f.token, &sink, &500),
        400
    );
}
