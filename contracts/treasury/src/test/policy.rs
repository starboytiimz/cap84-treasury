//! Token admission policy (allowlist, explicit denylist, min/max deposit bounds)
//! and admin recovery of misrouted unattributed SEP-41 transfers.

use soroban_sdk::{
    testutils::{Address as _, Events as _, MockAuth, MockAuthInvoke, MuxedAddress as _},
    Address, Event, IntoVal, MuxedAddress,
};

use super::Fixture;
use crate::{
    events::{AllowlistModeChanged, TokenConfigRemoved, TokenConfigured, UnattributedSwept},
    Error, TokenConfig,
};

#[test]
fn allowlist_mode_blocks_unlisted_tokens_and_admits_configured_tokens() {
    let f = Fixture::new();
    let (id, _) = f.open();
    let other_token = f
        .env
        .register_stellar_asset_contract_v2(Address::generate(&f.env))
        .address();
    let payer = f.funded(500);
    soroban_sdk::token::StellarAssetClient::new(&f.env, &other_token).mint(&payer, &500);

    assert!(!f.client.is_allowlist_enabled());
    assert_eq!(f.client.token_config(&f.token), None);

    f.client.set_allowlist_enabled(&true);
    let mode_events = f.env.events().all().filter_by_contract(&f.treasury);
    assert_eq!(
        mode_events,
        [AllowlistModeChanged {
            enabled: true,
            admin: f.admin.clone(),
        }
        .to_xdr(&f.env, &f.treasury)]
    );
    assert!(f.client.is_allowlist_enabled());

    // Unlisted tokens are now rejected on deposit.
    assert_eq!(
        f.client
            .try_deposit(&payer, &f.token, &f.w_address(id), &100),
        Err(Ok(Error::TokenNotAllowed))
    );

    // Admitting `f.token` allows it while `other_token` remains blocked.
    let cfg = TokenConfig {
        allowed: true,
        min_deposit: 50,
        max_deposit: 250,
    };
    f.client.configure_token(&f.token, &cfg);
    let cfg_events = f.env.events().all().filter_by_contract(&f.treasury);
    assert_eq!(
        cfg_events,
        [TokenConfigured {
            token: f.token.clone(),
            allowed: true,
            min_deposit: 50,
            max_deposit: 250,
            admin: f.admin.clone(),
        }
        .to_xdr(&f.env, &f.treasury)]
    );
    assert_eq!(f.client.token_config(&f.token), Some(cfg));

    assert_eq!(
        f.client.deposit(&payer, &f.token, &f.w_address(id), &100),
        100
    );
    assert_eq!(
        f.client
            .try_deposit(&payer, &other_token, &f.w_address(id), &100),
        Err(Ok(Error::TokenNotAllowed))
    );
}

#[test]
fn deposit_bounds_enforce_inclusive_min_max_and_uncapped_zero() {
    let f = Fixture::new();
    let (id, _) = f.open();
    let payer = f.funded(10_000);

    // Invalid configs are rejected up front.
    for bad in [
        TokenConfig {
            allowed: true,
            min_deposit: -1,
            max_deposit: 100,
        },
        TokenConfig {
            allowed: true,
            min_deposit: 0,
            max_deposit: -5,
        },
        TokenConfig {
            allowed: true,
            min_deposit: 200,
            max_deposit: 100,
        },
    ] {
        assert_eq!(
            f.client.try_configure_token(&f.token, &bad),
            Err(Ok(Error::InvalidTokenConfig))
        );
    }

    // Exact boundary inclusivity: [100, 500].
    f.client.configure_token(
        &f.token,
        &TokenConfig {
            allowed: true,
            min_deposit: 100,
            max_deposit: 500,
        },
    );
    assert_eq!(
        f.client
            .try_deposit(&payer, &f.token, &f.w_address(id), &99),
        Err(Ok(Error::DepositBelowMinimum))
    );
    assert_eq!(
        f.client
            .try_deposit(&payer, &f.token, &f.w_address(id), &501),
        Err(Ok(Error::DepositAboveMaximum))
    );
    assert_eq!(
        f.client.deposit(&payer, &f.token, &f.w_address(id), &100),
        100
    );
    assert_eq!(
        f.client.deposit(&payer, &f.token, &f.w_address(id), &500),
        600
    );

    // `max_deposit = 0` means uncapped above `min_deposit`.
    f.client.configure_token(
        &f.token,
        &TokenConfig {
            allowed: true,
            min_deposit: 250,
            max_deposit: 0,
        },
    );
    assert_eq!(
        f.client
            .try_deposit(&payer, &f.token, &f.w_address(id), &249),
        Err(Ok(Error::DepositBelowMinimum))
    );
    assert_eq!(
        f.client.deposit(&payer, &f.token, &f.w_address(id), &5_000),
        5_600
    );
}

#[test]
fn delisted_token_blocks_new_deposits_but_never_traps_existing_balances() {
    let f = Fixture::new();
    let (alice, alice_owner) = f.open();
    let (bob, _) = f.open();
    let payer = f.funded(1_000);

    // Deposit while open.
    f.client
        .deposit(&payer, &f.token, &f.w_address(alice), &600);

    // Explicit denylist in open mode (`allowlist_enabled == false`).
    f.client.configure_token(
        &f.token,
        &TokenConfig {
            allowed: false,
            min_deposit: 0,
            max_deposit: 0,
        },
    );
    assert_eq!(
        f.client
            .try_deposit(&payer, &f.token, &f.w_address(alice), &50),
        Err(Ok(Error::TokenNotAllowed))
    );

    // Existing holders can still transfer internally and withdraw freely.
    assert_eq!(
        f.client
            .transfer_internal(&alice_owner, &alice, &f.token, &f.w_address(bob), &200),
        (400, 200)
    );
    let dest = Address::generate(&f.env);
    assert_eq!(f.client.withdraw(&alice, &f.token, &dest, &400), 0);
    assert_eq!(f.client.withdraw(&bob, &f.token, &dest, &200), 0);
    assert_eq!(f.token_client.balance(&dest), 600);

    // Removing the config restores default open admission.
    f.client.remove_token_config(&f.token);
    let removed_events = f.env.events().all().filter_by_contract(&f.treasury);
    assert_eq!(
        removed_events,
        [TokenConfigRemoved {
            token: f.token.clone(),
            admin: f.admin.clone(),
        }
        .to_xdr(&f.env, &f.treasury)]
    );
    assert_eq!(f.client.token_config(&f.token), None);
    assert_eq!(
        f.client
            .deposit(&payer, &f.token, &f.w_address(alice), &100),
        100
    );
}

#[test]
fn token_policy_mutations_require_admin_authorisation() {
    let f = Fixture::strict();
    let stranger = Address::generate(&f.env);
    let cfg = TokenConfig {
        allowed: true,
        min_deposit: 10,
        max_deposit: 100,
    };

    f.env.mock_auths(&[MockAuth {
        address: &stranger,
        invoke: &MockAuthInvoke {
            contract: &f.treasury,
            fn_name: "set_allowlist_enabled",
            args: (true,).into_val(&f.env),
            sub_invokes: &[],
        },
    }]);
    assert!(f.client.try_set_allowlist_enabled(&true).is_err());

    f.env.mock_auths(&[MockAuth {
        address: &stranger,
        invoke: &MockAuthInvoke {
            contract: &f.treasury,
            fn_name: "configure_token",
            args: (f.token.clone(), cfg.clone()).into_val(&f.env),
            sub_invokes: &[],
        },
    }]);
    assert!(f.client.try_configure_token(&f.token, &cfg).is_err());

    f.env.mock_auths(&[MockAuth {
        address: &f.admin,
        invoke: &MockAuthInvoke {
            contract: &f.treasury,
            fn_name: "configure_token",
            args: (f.token.clone(), cfg.clone()).into_val(&f.env),
            sub_invokes: &[],
        },
    }]);
    f.client.configure_token(&f.token, &cfg);
    assert_eq!(f.client.token_config(&f.token), Some(cfg));
}

#[test]
fn sweep_unattributed_rescues_misrouted_transfers_without_touching_liabilities() {
    let f = Fixture::strict();
    f.env.mock_all_auths();
    let (alice, alice_owner) = f.open();
    let (closed, _) = f.open();
    f.client.close_account(&closed);

    let payer = f.funded(1_000);
    // 500 properly credited to Alice.
    f.client
        .deposit(&payer, &f.token, &f.w_address(alice), &500);
    // 150 mistakenly plain-transferred to unregistered memo id 9999.
    f.token_client.transfer(&payer, &f.w_address(9_999), &150);
    // 80 mistakenly plain-transferred to closed sub-account.
    f.token_client.transfer(&payer, &f.w_address(closed), &80);

    assert_eq!(f.client.liability(&f.token), 500);
    assert_eq!(f.client.unattributed(&f.token), 230);

    // Non-admin cannot sweep unattributed funds.
    let refund_base = Address::generate(&f.env);
    let refund_dest = MuxedAddress::new(refund_base.clone(), 777);
    f.env.mock_auths(&[MockAuth {
        address: &alice_owner,
        invoke: &MockAuthInvoke {
            contract: &f.treasury,
            fn_name: "sweep_unattributed",
            args: (f.token.clone(), refund_dest.clone(), 100_i128).into_val(&f.env),
            sub_invokes: &[],
        },
    }]);
    assert!(f
        .client
        .try_sweep_unattributed(&f.token, &refund_dest, &100)
        .is_err());

    f.env.mock_all_auths();
    // Cannot sweep back to the treasury itself, non-positive amounts, or > unattributed.
    assert_eq!(
        f.client
            .try_sweep_unattributed(&f.token, &f.w_address(alice), &10),
        Err(Ok(Error::SelfTransfer))
    );
    assert_eq!(
        f.client.try_sweep_unattributed(&f.token, &refund_dest, &0),
        Err(Ok(Error::InvalidAmount))
    );
    assert_eq!(
        f.client
            .try_sweep_unattributed(&f.token, &refund_dest, &231),
        Err(Ok(Error::InsufficientUnattributed))
    );

    // Admin sweeps 150 back to a muxed refund destination, then the remaining 80.
    let rem = f.client.sweep_unattributed(&f.token, &refund_dest, &150);
    let sweep_events = f.env.events().all().filter_by_contract(&f.treasury);
    assert_eq!(rem, 80);
    assert_eq!(
        sweep_events,
        [UnattributedSwept {
            token: f.token.clone(),
            to: refund_base.clone(),
            to_muxed_id: Some(777),
            amount: 150,
            remaining_unattributed: 80,
            admin: f.admin.clone(),
        }
        .to_xdr(&f.env, &f.treasury)]
    );

    assert_eq!(f.client.sweep_unattributed(&f.token, &refund_base, &80), 0);
    assert_eq!(f.token_client.balance(&refund_base), 230);

    // Alice's 500 liability is completely untouched and still 100% backed.
    assert_eq!(f.client.liability(&f.token), 500);
    assert_eq!(f.token_client.balance(&f.treasury), 500);
    assert_eq!(
        f.client.try_sweep_unattributed(&f.token, &refund_base, &1),
        Err(Ok(Error::InsufficientUnattributed))
    );
}
