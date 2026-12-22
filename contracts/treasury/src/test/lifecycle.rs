//! Sub-account lifecycle, metadata labels, delegated operators, owner indexing,
//! paginated directory views, admin freeze isolation and permanent account closure.

use soroban_sdk::{
    testutils::{Address as _, Events as _, MockAuth, MockAuthInvoke},
    vec, Address, Event, IntoVal, MuxedAddress, String,
};

use super::Fixture;
use crate::{
    events::{AccountLabelUpdated, AccountOpened, AccountStatusChanged, OperatorUpdated},
    storage::{MAX_ACCOUNTS_PER_OWNER, MAX_LABEL_LEN, MAX_PAGE_LIMIT},
    AccountStatus, Error,
};

#[test]
fn open_account_labeled_stores_label_and_emits_both_events() {
    let f = Fixture::new();
    let owner = Address::generate(&f.env);
    let label = String::from_str(&f.env, "merchant:acme-eu-01");
    let id = f.client.open_account_labeled(&owner, &label);

    let events = f.env.events().all().filter_by_contract(&f.treasury);
    assert_eq!(
        events,
        [
            AccountOpened {
                account_id: id,
                owner: owner.clone(),
            }
            .to_xdr(&f.env, &f.treasury),
            AccountLabelUpdated {
                account_id: id,
                label: Some(label.clone()),
            }
            .to_xdr(&f.env, &f.treasury),
        ]
    );
    let acc = f.client.account(&id);
    assert_eq!(acc.owner, owner);
    assert_eq!(acc.label, Some(label));
    assert_eq!(acc.status, AccountStatus::Active);
    assert_eq!(acc.operator, None);
    assert_eq!(acc.active_token_count, 0);
}

#[test]
fn label_validation_rejects_empty_padded_non_ascii_and_oversized_strings() {
    let f = Fixture::new();
    let owner = Address::generate(&f.env);
    let (id, existing_owner) = f.open();

    let max_ok = std::string::String::from_utf8(std::vec![b'a'; MAX_LABEL_LEN]).unwrap();
    let too_long = std::string::String::from_utf8(std::vec![b'a'; MAX_LABEL_LEN + 1]).unwrap();

    for bad in [
        "",
        " leading",
        "trailing ",
        "   ",
        "line\nbreak",
        "tab\there",
    ] {
        let s = String::from_str(&f.env, bad);
        assert_eq!(
            f.client.try_open_account_labeled(&owner, &s),
            Err(Ok(Error::InvalidLabel)),
            "rejected open label {bad:?}"
        );
        assert_eq!(
            f.client.try_set_account_label(&id, &Some(s)),
            Err(Ok(Error::InvalidLabel)),
            "rejected set label {bad:?}"
        );
    }

    // Non-ASCII UTF-8 bytes are also rejected.
    let non_ascii = String::from_str(&f.env, "treasury-\u{00e9}");
    assert_eq!(
        f.client.try_open_account_labeled(&owner, &non_ascii),
        Err(Ok(Error::InvalidLabel))
    );
    assert_eq!(
        f.client
            .try_open_account_labeled(&owner, &String::from_str(&f.env, &too_long)),
        Err(Ok(Error::InvalidLabel))
    );

    // Exact 64-byte printable ASCII with interior spaces is accepted, then cleared.
    let ok_str = String::from_str(&f.env, &max_ok);
    f.client.set_account_label(&id, &Some(ok_str.clone()));
    assert_eq!(f.env.auths()[0].0, existing_owner);
    assert_eq!(f.client.account(&id).label, Some(ok_str));

    let spaced = String::from_str(&f.env, "Desk A / Invoice 2026-42");
    f.client.set_account_label(&id, &Some(spaced.clone()));
    assert_eq!(f.client.account(&id).label, Some(spaced));

    f.client.set_account_label(&id, &None);
    assert_eq!(f.client.account(&id).label, None);
}

#[test]
fn owner_index_tracks_creations_transfers_and_enforces_cap() {
    let f = Fixture::new();
    let alice = Address::generate(&f.env);
    let bob = Address::generate(&f.env);

    assert_eq!(f.client.owner_accounts(&alice), vec![&f.env]);
    let a1 = f.client.open_account(&alice);
    let a2 = f.client.open_account(&alice);
    let b1 = f.client.open_account(&bob);
    let a3 = f.client.open_account(&alice);

    assert_eq!(f.client.owner_accounts(&alice), vec![&f.env, a1, a2, a3]);
    assert_eq!(f.client.owner_accounts(&bob), vec![&f.env, b1]);

    // Move middle account `a2` from Alice to Bob.
    f.client.transfer_account(&a2, &bob);
    assert_eq!(f.client.owner_accounts(&alice), vec![&f.env, a1, a3]);
    assert_eq!(f.client.owner_accounts(&bob), vec![&f.env, b1, a2]);

    // Move remaining Alice accounts away so her index empties cleanly.
    f.client.transfer_account(&a1, &bob);
    f.client.transfer_account(&a3, &bob);
    assert_eq!(f.client.owner_accounts(&alice), vec![&f.env]);
    assert_eq!(f.client.owner_accounts(&bob), vec![&f.env, b1, a2, a1, a3]);
}

#[test]
fn owner_account_cap_prevents_unbounded_index_growth() {
    let f = Fixture::new();
    let whale = Address::generate(&f.env);
    for _ in 0..MAX_ACCOUNTS_PER_OWNER {
        f.client.open_account(&whale);
    }
    assert_eq!(
        f.client.owner_accounts(&whale).len(),
        MAX_ACCOUNTS_PER_OWNER
    );
    assert_eq!(
        f.client.try_open_account(&whale),
        Err(Ok(Error::OwnerAccountLimit))
    );

    // Transferring another owner's account into a full owner also fails cleanly.
    let (other_id, _) = f.open();
    assert_eq!(
        f.client.try_transfer_account(&other_id, &whale),
        Err(Ok(Error::OwnerAccountLimit))
    );
}

#[test]
fn accounts_page_paginates_sequentially_and_validates_limits() {
    let f = Fixture::new();
    assert_eq!(
        f.client.try_accounts_page(&1, &0),
        Err(Ok(Error::InvalidPageLimit))
    );
    assert_eq!(
        f.client.try_accounts_page(&1, &(MAX_PAGE_LIMIT + 1)),
        Err(Ok(Error::InvalidPageLimit))
    );
    assert_eq!(f.client.accounts_page(&1, &10).len(), 0);

    for _ in 0..5 {
        f.open();
    }
    // `start_id = 0` clamps to `1`.
    let first = f.client.accounts_page(&0, &2);
    assert_eq!(first.len(), 2);
    assert_eq!(first.get(0).unwrap().id, 1);
    assert_eq!(first.get(1).unwrap().id, 2);

    let second = f.client.accounts_page(&3, &2);
    assert_eq!(second.len(), 2);
    assert_eq!(second.get(0).unwrap().id, 3);
    assert_eq!(second.get(1).unwrap().id, 4);

    let tail = f.client.accounts_page(&5, &10);
    assert_eq!(tail.len(), 1);
    assert_eq!(tail.get(0).unwrap().id, 5);

    assert_eq!(f.client.accounts_page(&6, &10).len(), 0);
}

#[test]
fn delegated_operator_can_withdraw_via_withdraw_as_but_cannot_mutate_account() {
    let f = Fixture::strict();
    f.env.mock_all_auths();
    let (id, owner) = f.open();
    let operator = Address::generate(&f.env);
    let payer = f.funded(500);
    f.client.deposit(&payer, &f.token, &f.w_address(id), &500);

    // Owner cannot set itself as operator.
    assert_eq!(
        f.client.try_set_operator(&id, &Some(owner.clone())),
        Err(Ok(Error::InvalidOperator))
    );

    f.client.set_operator(&id, &Some(operator.clone()));
    assert_eq!(
        f.env.events().all().filter_by_contract(&f.treasury),
        [OperatorUpdated {
            account_id: id,
            operator: Some(operator.clone()),
        }
        .to_xdr(&f.env, &f.treasury)]
    );
    assert_eq!(f.client.account(&id).operator, Some(operator.clone()));

    let dest = Address::generate(&f.env);
    let withdraw_as_args = (
        operator.clone(),
        id,
        f.token.clone(),
        MuxedAddress::from(dest.clone()),
        120_i128,
    )
        .into_val(&f.env);

    // Operator signing `withdraw_as` succeeds.
    f.env.mock_auths(&[MockAuth {
        address: &operator,
        invoke: &MockAuthInvoke {
            contract: &f.treasury,
            fn_name: "withdraw_as",
            args: withdraw_as_args,
            sub_invokes: &[],
        },
    }]);
    assert_eq!(
        f.client.withdraw_as(&operator, &id, &f.token, &dest, &120),
        380
    );
    assert_eq!(f.token_client.balance(&dest), 120);

    // Operator signing `transfer_account` or `set_operator` must fail (owner-only).
    let thief = Address::generate(&f.env);
    f.env.mock_auths(&[MockAuth {
        address: &operator,
        invoke: &MockAuthInvoke {
            contract: &f.treasury,
            fn_name: "transfer_account",
            args: (id, thief.clone()).into_val(&f.env),
            sub_invokes: &[],
        },
    }]);
    assert!(f.client.try_transfer_account(&id, &thief).is_err());

    // Stranger calling `withdraw_as` with their own valid signature gets typed NotAuthorized.
    let stranger = Address::generate(&f.env);
    f.env.mock_auths(&[MockAuth {
        address: &stranger,
        invoke: &MockAuthInvoke {
            contract: &f.treasury,
            fn_name: "withdraw_as",
            args: (
                stranger.clone(),
                id,
                f.token.clone(),
                MuxedAddress::from(dest.clone()),
                10_i128,
            )
                .into_val(&f.env),
            sub_invokes: &[],
        },
    }]);
    assert_eq!(
        f.client
            .try_withdraw_as(&stranger, &id, &f.token, &dest, &10),
        Err(Ok(Error::NotAuthorized))
    );

    // Owner itself can also use `withdraw_as`.
    f.env.mock_auths(&[MockAuth {
        address: &owner,
        invoke: &MockAuthInvoke {
            contract: &f.treasury,
            fn_name: "withdraw_as",
            args: (
                owner.clone(),
                id,
                f.token.clone(),
                MuxedAddress::from(dest.clone()),
                80_i128,
            )
                .into_val(&f.env),
            sub_invokes: &[],
        },
    }]);
    assert_eq!(f.client.withdraw_as(&owner, &id, &f.token, &dest, &80), 300);
}

#[test]
fn transfer_account_automatically_revokes_operator() {
    let f = Fixture::new();
    let (id, _) = f.open();
    let operator = Address::generate(&f.env);
    let heir = Address::generate(&f.env);
    let payer = f.funded(200);
    f.client.deposit(&payer, &f.token, &f.w_address(id), &200);
    f.client.set_operator(&id, &Some(operator.clone()));

    f.client.transfer_account(&id, &heir);
    assert_eq!(f.client.account(&id).operator, None);

    let dest = Address::generate(&f.env);
    assert_eq!(
        f.client
            .try_withdraw_as(&operator, &id, &f.token, &dest, &10),
        Err(Ok(Error::NotAuthorized))
    );
}

#[test]
fn freeze_isolates_one_sub_account_even_during_global_pause_recovery() {
    let f = Fixture::strict();
    f.env.mock_all_auths();
    let (suspect, suspect_owner) = f.open();
    let (good, _) = f.open();
    let payer = f.funded(1_000);
    f.client
        .deposit(&payer, &f.token, &f.w_address(suspect), &300);
    f.client.deposit(&payer, &f.token, &f.w_address(good), &200);

    // Non-admin cannot freeze.
    f.env.mock_auths(&[MockAuth {
        address: &suspect_owner,
        invoke: &MockAuthInvoke {
            contract: &f.treasury,
            fn_name: "freeze_account",
            args: (suspect,).into_val(&f.env),
            sub_invokes: &[],
        },
    }]);
    assert!(f.client.try_freeze_account(&suspect).is_err());

    // Incident flow: global pause -> freeze suspect -> unpause.
    f.env.mock_all_auths();
    f.client.pause();
    f.client.freeze_account(&suspect);
    assert_eq!(
        f.env.events().all().filter_by_contract(&f.treasury),
        [AccountStatusChanged {
            account_id: suspect,
            status: AccountStatus::Frozen,
            actor: f.admin.clone(),
        }
        .to_xdr(&f.env, &f.treasury)]
    );
    f.client.unpause();

    // `good` operates normally while `suspect` is completely blocked.
    let dest = Address::generate(&f.env);
    assert_eq!(f.client.withdraw(&good, &f.token, &dest, &50), 150);

    assert_eq!(
        f.client
            .try_deposit(&payer, &f.token, &f.w_address(suspect), &10),
        Err(Ok(Error::AccountFrozen))
    );
    assert_eq!(
        f.client.try_withdraw(&suspect, &f.token, &dest, &10),
        Err(Ok(Error::AccountFrozen))
    );
    assert_eq!(
        f.client
            .try_withdraw_as(&suspect_owner, &suspect, &f.token, &dest, &10),
        Err(Ok(Error::AccountFrozen))
    );
    assert_eq!(
        f.client.try_transfer_account(&suspect, &dest),
        Err(Ok(Error::AccountFrozen))
    );
    assert_eq!(
        f.client.try_set_operator(&suspect, &Some(dest.clone())),
        Err(Ok(Error::AccountFrozen))
    );
    assert_eq!(
        f.client.try_set_account_label(&suspect, &None),
        Err(Ok(Error::AccountFrozen))
    );

    // Direct SEP-41 transfer that already landed on-chain CAN still be attributed
    // to the frozen sub-account by admin, keeping books reconciled while locked.
    f.token_client.transfer(&payer, &f.w_address(suspect), &40);
    assert_eq!(f.client.attribute(&f.token, &suspect, &40), 340);
    assert_eq!(
        f.client.try_withdraw(&suspect, &f.token, &dest, &1),
        Err(Ok(Error::AccountFrozen))
    );

    // Unfreezing restores full owner access.
    f.client.unfreeze_account(&suspect);
    assert_eq!(f.client.account(&suspect).status, AccountStatus::Active);
    assert_eq!(f.client.withdraw(&suspect, &f.token, &dest, &340), 0);
}

#[test]
fn close_account_enforces_zero_balances_across_all_tokens_and_is_terminal() {
    let f = Fixture::new();
    let (id, _) = f.open();
    let second_token = f
        .env
        .register_stellar_asset_contract_v2(Address::generate(&f.env))
        .address();
    let payer = f.funded(100);
    soroban_sdk::token::StellarAssetClient::new(&f.env, &second_token).mint(&payer, &50);

    f.client.deposit(&payer, &f.token, &f.w_address(id), &100);
    f.client
        .deposit(&payer, &second_token, &f.w_address(id), &50);
    assert_eq!(f.client.account(&id).active_token_count, 2);

    // Cannot close while holding balances.
    assert_eq!(
        f.client.try_close_account(&id),
        Err(Ok(Error::NonZeroBalance))
    );

    // Draining only the first token still leaves active_token_count == 1.
    let dest = Address::generate(&f.env);
    f.client.withdraw(&id, &f.token, &dest, &100);
    assert_eq!(f.client.account(&id).active_token_count, 1);
    assert_eq!(
        f.client.try_close_account(&id),
        Err(Ok(Error::NonZeroBalance))
    );

    // Draining the second token drops active_token_count to 0 and unlocks closure.
    f.client.withdraw(&id, &second_token, &dest, &50);
    assert_eq!(f.client.account(&id).active_token_count, 0);

    let operator = Address::generate(&f.env);
    f.client.set_operator(&id, &Some(operator));
    f.client.close_account(&id);

    let closed = f.client.account(&id);
    assert_eq!(closed.status, AccountStatus::Closed);
    assert_eq!(closed.operator, None);

    // Closed state is strictly terminal: deposits, attributions, freeze/unfreeze and re-close all fail.
    let more = f.funded(25);
    assert_eq!(
        f.client.try_deposit(&more, &f.token, &f.w_address(id), &10),
        Err(Ok(Error::AccountClosed))
    );
    f.token_client.transfer(&more, &f.w_address(id), &15);
    assert_eq!(
        f.client.try_attribute(&f.token, &id, &15),
        Err(Ok(Error::AccountClosed))
    );
    assert_eq!(
        f.client.try_freeze_account(&id),
        Err(Ok(Error::AccountClosed))
    );
    assert_eq!(
        f.client.try_unfreeze_account(&id),
        Err(Ok(Error::AccountClosed))
    );
    assert_eq!(
        f.client.try_close_account(&id),
        Err(Ok(Error::AccountClosed))
    );
}
