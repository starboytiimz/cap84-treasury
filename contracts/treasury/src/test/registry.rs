use soroban_sdk::{
    testutils::{Address as _, Events as _},
    Address, Event,
};

use super::Fixture;
use crate::{
    events::{AccountOpened, AccountTransferred},
    Error,
};

#[test]
fn ids_are_sequential_from_one() {
    let f = Fixture::new();
    assert_eq!(f.client.account_count(), 0);
    let ids: [u64; 3] = core::array::from_fn(|_| f.open().0);
    assert_eq!(ids, [1, 2, 3]);
    assert_eq!(f.client.account_count(), 3);
}

#[test]
fn open_account_records_owner_and_ledger() {
    let f = Fixture::new();
    let owner = Address::generate(&f.env);
    let id = f.client.open_account(&owner);
    let account = f.client.account(&id);
    assert_eq!(account.owner, owner);
    assert_eq!(account.opened_at_ledger, f.env.ledger().sequence());
}

#[test]
fn open_account_emits_event() {
    let f = Fixture::new();
    let owner = Address::generate(&f.env);
    let id = f.client.open_account(&owner);
    assert_eq!(
        f.env.events().all().filter_by_contract(&f.treasury),
        [AccountOpened {
            account_id: id,
            owner
        }
        .to_xdr(&f.env, &f.treasury)]
    );
}

#[test]
fn id_zero_is_never_registered() {
    let f = Fixture::new();
    f.open();
    assert_eq!(f.client.try_account(&0), Err(Ok(Error::UnknownAccount)));
}

#[test]
fn unknown_account_lookup_fails() {
    let f = Fixture::new();
    assert_eq!(f.client.try_account(&42), Err(Ok(Error::UnknownAccount)));
}

#[test]
fn open_account_requires_owner_auth() {
    let f = Fixture::new();
    let owner = Address::generate(&f.env);
    f.client.open_account(&owner);
    let auths = f.env.auths();
    assert_eq!(auths.len(), 1);
    assert_eq!(auths[0].0, owner);
}

#[test]
fn open_account_without_auth_fails() {
    let f = Fixture::strict();
    let owner = Address::generate(&f.env);
    assert!(f.client.try_open_account(&owner).is_err());
    assert_eq!(f.client.account_count(), 0);
}

#[test]
fn transfer_account_moves_ownership_and_emits() {
    let f = Fixture::new();
    let (id, owner) = f.open();
    let heir = Address::generate(&f.env);
    f.client.transfer_account(&id, &heir);
    let auths = f.env.auths();
    let events = f.env.events().all().filter_by_contract(&f.treasury);
    assert_eq!(auths[0].0, owner);
    assert_eq!(
        events,
        [AccountTransferred {
            account_id: id,
            previous_owner: owner,
            new_owner: heir.clone(),
        }
        .to_xdr(&f.env, &f.treasury)]
    );
    assert_eq!(f.client.account(&id).owner, heir);
}

#[test]
fn transfer_account_rejects_same_owner() {
    let f = Fixture::new();
    let (id, owner) = f.open();
    assert_eq!(
        f.client.try_transfer_account(&id, &owner),
        Err(Ok(Error::SameOwner))
    );
}

#[test]
fn transfer_account_unknown_id_fails() {
    let f = Fixture::new();
    let heir = Address::generate(&f.env);
    assert_eq!(
        f.client.try_transfer_account(&9, &heir),
        Err(Ok(Error::UnknownAccount))
    );
}

#[test]
fn old_owner_loses_withdraw_rights_after_transfer() {
    use soroban_sdk::testutils::{MockAuth, MockAuthInvoke};
    use soroban_sdk::IntoVal;

    let f = Fixture::new();
    let (id, owner) = f.open();
    let depositor = f.funded(100);
    f.client
        .deposit(&depositor, &f.token, &f.w_address(id), &100);
    let heir = Address::generate(&f.env);
    f.client.transfer_account(&id, &heir);

    let dest = Address::generate(&f.env);
    let args = (
        id,
        f.token.clone(),
        soroban_sdk::MuxedAddress::from(dest.clone()),
        10_i128,
    );
    // Only the previous owner signs: must be rejected.
    f.env.mock_auths(&[MockAuth {
        address: &owner,
        invoke: &MockAuthInvoke {
            contract: &f.treasury,
            fn_name: "withdraw",
            args: args.clone().into_val(&f.env),
            sub_invokes: &[],
        },
    }]);
    assert!(f.client.try_withdraw(&id, &f.token, &dest, &10).is_err());
    // The new owner signing is accepted.
    f.env.mock_auths(&[MockAuth {
        address: &heir,
        invoke: &MockAuthInvoke {
            contract: &f.treasury,
            fn_name: "withdraw",
            args: args.into_val(&f.env),
            sub_invokes: &[],
        },
    }]);
    f.client.withdraw(&id, &f.token, &dest, &10);
    assert_eq!(f.token_client.balance(&dest), 10);
}
