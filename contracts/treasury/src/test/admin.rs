use soroban_sdk::{
    testutils::{Address as _, Events as _, MockAuth, MockAuthInvoke},
    Address, Event, IntoVal,
};

use super::Fixture;
use crate::{
    events::{AdminChanged, AdminProposed, PauseChanged},
    Error,
};

#[test]
fn constructor_sets_admin_and_starts_unpaused() {
    let f = Fixture::new();
    assert_eq!(f.client.admin(), f.admin);
    assert!(!f.client.is_paused());
    assert_eq!(f.client.pending_admin(), None);
}

#[test]
fn pause_blocks_every_state_changing_user_path() {
    let f = Fixture::new();
    let (id, owner) = f.open();
    let payer = f.funded(100);
    f.client.deposit(&payer, &f.token, &f.w_address(id), &60);
    f.token_client.transfer(&payer, &f.w_address(id), &10);

    f.client.pause();
    assert!(f.client.is_paused());

    let dest = Address::generate(&f.env);
    assert_eq!(f.client.try_open_account(&owner), Err(Ok(Error::Paused)));
    assert_eq!(
        f.client.try_deposit(&payer, &f.token, &f.w_address(id), &1),
        Err(Ok(Error::Paused))
    );
    assert_eq!(
        f.client.try_withdraw(&id, &f.token, &dest, &1),
        Err(Ok(Error::Paused))
    );
    assert_eq!(
        f.client.try_transfer_account(&id, &dest),
        Err(Ok(Error::Paused))
    );
    assert_eq!(
        f.client.try_attribute(&f.token, &id, &1),
        Err(Ok(Error::Paused))
    );
    // Reads keep working while paused.
    assert_eq!(f.client.balance_of(&id, &f.token), 60);
    assert_eq!(f.client.unattributed(&f.token), 10);
}

#[test]
fn unpause_restores_service() {
    let f = Fixture::new();
    let (id, _) = f.open();
    let payer = f.funded(10);
    f.client.pause();
    f.client.unpause();
    assert!(!f.client.is_paused());
    assert_eq!(
        f.client.deposit(&payer, &f.token, &f.w_address(id), &10),
        10
    );
}

#[test]
fn pause_and_unpause_are_idempotent() {
    let f = Fixture::new();
    f.client.pause();
    f.client.pause();
    assert!(f.client.is_paused());
    f.client.unpause();
    f.client.unpause();
    assert!(!f.client.is_paused());
}

#[test]
fn pause_emits_event() {
    let f = Fixture::new();
    f.client.pause();
    assert_eq!(
        f.env.events().all().filter_by_contract(&f.treasury),
        [PauseChanged {
            paused: true,
            admin: f.admin.clone()
        }
        .to_xdr(&f.env, &f.treasury)]
    );
}

#[test]
fn only_the_admin_can_pause_or_unpause() {
    let f = Fixture::strict();
    let stranger = Address::generate(&f.env);
    for fn_name in ["pause", "unpause"] {
        let invoke = MockAuthInvoke {
            contract: &f.treasury,
            fn_name,
            args: ().into_val(&f.env),
            sub_invokes: &[],
        };
        f.env.mock_auths(&[MockAuth {
            address: &stranger,
            invoke: &invoke,
        }]);
        let result = if fn_name == "pause" {
            f.client.try_pause()
        } else {
            f.client.try_unpause()
        };
        assert!(result.is_err(), "{fn_name} accepted a stranger");
    }
    assert!(!f.client.is_paused());

    let invoke = MockAuthInvoke {
        contract: &f.treasury,
        fn_name: "pause",
        args: ().into_val(&f.env),
        sub_invokes: &[],
    };
    f.env.mock_auths(&[MockAuth {
        address: &f.admin,
        invoke: &invoke,
    }]);
    f.client.pause();
    assert!(f.client.is_paused());
}

#[test]
fn admin_handover_is_two_step() {
    let f = Fixture::new();
    let next = Address::generate(&f.env);

    f.client.propose_admin(&next);
    // Events and auths describe only the latest top-level call: read them first.
    let proposed_events = f.env.events().all().filter_by_contract(&f.treasury);
    assert_eq!(
        proposed_events,
        [AdminProposed {
            admin: f.admin.clone(),
            proposed: next.clone()
        }
        .to_xdr(&f.env, &f.treasury)]
    );
    assert_eq!(f.client.pending_admin(), Some(next.clone()));
    assert_eq!(
        f.client.admin(),
        f.admin,
        "proposal alone must not change the admin"
    );

    f.client.accept_admin();
    let accept_auths = f.env.auths();
    let accept_events = f.env.events().all().filter_by_contract(&f.treasury);
    assert_eq!(accept_auths[0].0, next);
    assert_eq!(
        accept_events,
        [AdminChanged {
            previous: f.admin.clone(),
            current: next.clone()
        }
        .to_xdr(&f.env, &f.treasury)]
    );
    assert_eq!(f.client.admin(), next);
    assert_eq!(f.client.pending_admin(), None);
}

#[test]
fn accept_admin_without_a_proposal_fails() {
    let f = Fixture::new();
    assert_eq!(f.client.try_accept_admin(), Err(Ok(Error::NotPendingAdmin)));
}

#[test]
fn only_the_proposed_admin_can_accept() {
    let f = Fixture::strict();
    let next = Address::generate(&f.env);
    let propose = MockAuthInvoke {
        contract: &f.treasury,
        fn_name: "propose_admin",
        args: (next.clone(),).into_val(&f.env),
        sub_invokes: &[],
    };
    f.env.mock_auths(&[MockAuth {
        address: &f.admin,
        invoke: &propose,
    }]);
    f.client.propose_admin(&next);

    let accept = MockAuthInvoke {
        contract: &f.treasury,
        fn_name: "accept_admin",
        args: ().into_val(&f.env),
        sub_invokes: &[],
    };
    // Neither the outgoing admin nor a stranger can complete the handover.
    for impostor in [f.admin.clone(), Address::generate(&f.env)] {
        f.env.mock_auths(&[MockAuth {
            address: &impostor,
            invoke: &accept,
        }]);
        assert!(f.client.try_accept_admin().is_err());
    }
    assert_eq!(f.client.admin(), f.admin);
}

#[test]
fn a_new_proposal_replaces_the_previous_one() {
    let f = Fixture::new();
    let first = Address::generate(&f.env);
    let second = Address::generate(&f.env);
    f.client.propose_admin(&first);
    f.client.propose_admin(&second);
    assert_eq!(f.client.pending_admin(), Some(second.clone()));
    f.client.accept_admin();
    assert_eq!(f.client.admin(), second);
}

#[test]
fn former_admin_loses_privileges_after_handover() {
    let f = Fixture::strict();
    f.env.mock_all_auths();
    let next = Address::generate(&f.env);
    f.client.propose_admin(&next);
    f.client.accept_admin();

    let invoke = MockAuthInvoke {
        contract: &f.treasury,
        fn_name: "pause",
        args: ().into_val(&f.env),
        sub_invokes: &[],
    };
    f.env.mock_auths(&[MockAuth {
        address: &f.admin,
        invoke: &invoke,
    }]);
    assert!(f.client.try_pause().is_err());
    f.env.mock_auths(&[MockAuth {
        address: &next,
        invoke: &invoke,
    }]);
    f.client.pause();
}

#[test]
fn only_the_admin_can_propose() {
    let f = Fixture::strict();
    let stranger = Address::generate(&f.env);
    let next = Address::generate(&f.env);
    let invoke = MockAuthInvoke {
        contract: &f.treasury,
        fn_name: "propose_admin",
        args: (next.clone(),).into_val(&f.env),
        sub_invokes: &[],
    };
    f.env.mock_auths(&[MockAuth {
        address: &stranger,
        invoke: &invoke,
    }]);
    assert!(f.client.try_propose_admin(&next).is_err());
    assert_eq!(f.client.pending_admin(), None);
}
