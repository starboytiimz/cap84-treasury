//! Rolling-window outflow budgets: per sub-account, per token caps on
//! external payouts that bind owners and operators alike.

use soroban_sdk::{
    testutils::{Address as _, Events as _, Ledger as _, MockAuth, MockAuthInvoke},
    Address, Event, IntoVal, MuxedAddress,
};

use super::Fixture;
use crate::{
    events::OutflowBudgetUpdated, storage::MAX_OUTFLOW_WINDOW_LEDGERS, Error, OutflowBudget, Payout,
};

const WINDOW: u32 = 100;

fn funded_account<'a>(f: &Fixture<'a>, amount: i128) -> (u64, Address) {
    let (id, owner) = f.open();
    let payer = f.funded(amount);
    f.client
        .deposit(&payer, &f.token, &f.w_address(id), &amount);
    (id, owner)
}

fn advance(f: &Fixture, ledgers: u32) {
    f.env.ledger().with_mut(|li| li.sequence_number += ledgers);
}

#[test]
fn no_budget_means_unlimited_and_reports_none() {
    let f = Fixture::new();
    let (id, _) = funded_account(&f, 1_000);
    assert_eq!(f.client.outflow_budget(&id, &f.token), None);
    assert_eq!(f.client.outflow_remaining(&id, &f.token), None);
    let dest = Address::generate(&f.env);
    f.client.withdraw(&id, &f.token, &dest, &1_000);
    assert_eq!(f.token_client.balance(&dest), 1_000);
}

#[test]
fn budget_is_enforced_across_payouts_within_a_window() {
    let f = Fixture::new();
    let (id, _) = funded_account(&f, 1_000);
    f.client.set_outflow_budget(&id, &f.token, &WINDOW, &300);
    assert_eq!(
        f.client.outflow_budget(&id, &f.token),
        Some(OutflowBudget {
            window_ledgers: WINDOW,
            max_amount: 300
        })
    );
    assert_eq!(f.client.outflow_remaining(&id, &f.token), Some(300));

    let dest = Address::generate(&f.env);
    f.client.withdraw(&id, &f.token, &dest, &120);
    f.client.withdraw(&id, &f.token, &dest, &180);
    assert_eq!(f.client.outflow_remaining(&id, &f.token), Some(0));
    assert_eq!(
        f.client.try_withdraw(&id, &f.token, &dest, &1),
        Err(Ok(Error::OutflowBudgetExceeded))
    );
    // A rejected payout leaves both the ledger and the destination untouched.
    assert_eq!(f.client.balance_of(&id, &f.token), 700);
    assert_eq!(f.token_client.balance(&dest), 300);
}

#[test]
fn window_rolls_over_after_the_configured_ledgers() {
    let f = Fixture::new();
    let (id, _) = funded_account(&f, 1_000);
    f.client.set_outflow_budget(&id, &f.token, &WINDOW, &300);
    let dest = Address::generate(&f.env);

    f.client.withdraw(&id, &f.token, &dest, &300);
    advance(&f, WINDOW - 1);
    assert_eq!(f.client.outflow_remaining(&id, &f.token), Some(0));
    assert_eq!(
        f.client.try_withdraw(&id, &f.token, &dest, &1),
        Err(Ok(Error::OutflowBudgetExceeded))
    );

    advance(&f, 1);
    assert_eq!(f.client.outflow_remaining(&id, &f.token), Some(300));
    f.client.withdraw(&id, &f.token, &dest, &250);
    assert_eq!(f.client.outflow_remaining(&id, &f.token), Some(50));
}

#[test]
fn a_single_payout_larger_than_the_cap_is_rejected_outright() {
    let f = Fixture::new();
    let (id, _) = funded_account(&f, 1_000);
    f.client.set_outflow_budget(&id, &f.token, &WINDOW, &300);
    let dest = Address::generate(&f.env);
    assert_eq!(
        f.client.try_withdraw(&id, &f.token, &dest, &301),
        Err(Ok(Error::OutflowBudgetExceeded))
    );
    assert_eq!(f.client.outflow_remaining(&id, &f.token), Some(300));
}

#[test]
fn operators_and_owners_draw_from_the_same_budget() {
    let f = Fixture::new();
    let (id, owner) = funded_account(&f, 1_000);
    let operator = Address::generate(&f.env);
    f.client.set_operator(&id, &Some(operator.clone()));
    f.client.set_outflow_budget(&id, &f.token, &WINDOW, &500);
    let dest = Address::generate(&f.env);
    let sink: MuxedAddress = dest.clone().into();

    f.client.withdraw_as(&operator, &id, &f.token, &sink, &200);
    f.client.withdraw_as(&owner, &id, &f.token, &sink, &200);
    f.client.withdraw(&id, &f.token, &dest, &100);
    assert_eq!(
        f.client.try_withdraw_as(&owner, &id, &f.token, &sink, &1),
        Err(Ok(Error::OutflowBudgetExceeded))
    );
    assert_eq!(
        f.client
            .try_withdraw_as(&operator, &id, &f.token, &sink, &1),
        Err(Ok(Error::OutflowBudgetExceeded))
    );
}

#[test]
fn batch_withdrawals_are_charged_as_one_total_and_rolled_back_together() {
    let f = Fixture::new();
    let (id, owner) = funded_account(&f, 1_000);
    f.client.set_outflow_budget(&id, &f.token, &WINDOW, &400);
    let a = Address::generate(&f.env);
    let b = Address::generate(&f.env);
    let batch = |x: i128, y: i128| {
        soroban_sdk::vec![
            &f.env,
            Payout {
                to: a.clone().into(),
                amount: x
            },
            Payout {
                to: b.clone().into(),
                amount: y
            },
        ]
    };

    assert_eq!(
        f.client
            .try_withdraw_batch(&owner, &id, &f.token, &batch(250, 200)),
        Err(Ok(Error::OutflowBudgetExceeded))
    );
    assert_eq!(f.token_client.balance(&a) + f.token_client.balance(&b), 0);
    assert_eq!(f.client.outflow_remaining(&id, &f.token), Some(400));

    f.client
        .withdraw_batch(&owner, &id, &f.token, &batch(250, 150));
    assert_eq!(f.client.outflow_remaining(&id, &f.token), Some(0));
    assert_eq!(f.client.balance_of(&id, &f.token), 600);
}

#[test]
fn budgets_are_scoped_to_account_and_token() {
    let f = Fixture::new();
    let (limited, _) = funded_account(&f, 1_000);
    let (free, _) = funded_account(&f, 1_000);
    f.client
        .set_outflow_budget(&limited, &f.token, &WINDOW, &10);
    let dest = Address::generate(&f.env);

    f.client.withdraw(&free, &f.token, &dest, &900);

    // A second token on the capped account has no budget of its own.
    let issuer = Address::generate(&f.env);
    let other = f.env.register_stellar_asset_contract_v2(issuer).address();
    let payer = Address::generate(&f.env);
    soroban_sdk::token::StellarAssetClient::new(&f.env, &other).mint(&payer, &500);
    f.client
        .deposit(&payer, &other, &f.w_address(limited), &500);
    f.client.withdraw(&limited, &other, &dest, &500);
    assert_eq!(f.client.outflow_remaining(&limited, &other), None);
    assert_eq!(f.client.outflow_remaining(&limited, &f.token), Some(10));
}

#[test]
fn internal_settlement_does_not_consume_the_outflow_budget() {
    let f = Fixture::new();
    let (from, owner) = funded_account(&f, 1_000);
    let (to, _) = f.open();
    f.client.set_outflow_budget(&from, &f.token, &WINDOW, &50);
    f.client
        .transfer_internal(&owner, &from, &f.token, &f.w_address(to), &900);
    assert_eq!(f.client.outflow_remaining(&from, &f.token), Some(50));
    assert_eq!(f.client.balance_of(&to, &f.token), 900);
}

#[test]
fn reconfiguring_resets_usage_and_zero_cap_clears_the_budget() {
    let f = Fixture::new();
    let (id, _) = funded_account(&f, 1_000);
    let dest = Address::generate(&f.env);
    f.client.set_outflow_budget(&id, &f.token, &WINDOW, &100);
    f.client.withdraw(&id, &f.token, &dest, &100);

    f.client.set_outflow_budget(&id, &f.token, &WINDOW, &200);
    assert_eq!(f.client.outflow_remaining(&id, &f.token), Some(200));

    f.client.withdraw(&id, &f.token, &dest, &200);
    f.client.set_outflow_budget(&id, &f.token, &0, &0);
    assert_eq!(f.client.outflow_budget(&id, &f.token), None);
    f.client.withdraw(&id, &f.token, &dest, &500);
    assert_eq!(f.token_client.balance(&dest), 800);
}

#[test]
fn invalid_budget_parameters_are_rejected() {
    let f = Fixture::new();
    let (id, _) = funded_account(&f, 10);
    for (window, cap) in [(WINDOW, -1), (0, 5), (MAX_OUTFLOW_WINDOW_LEDGERS + 1, 5)] {
        assert_eq!(
            f.client
                .try_set_outflow_budget(&id, &f.token, &window, &cap),
            Err(Ok(Error::InvalidOutflowBudget))
        );
    }
    f.client
        .set_outflow_budget(&id, &f.token, &MAX_OUTFLOW_WINDOW_LEDGERS, &5);
    assert_eq!(
        f.client.try_outflow_budget(&99, &f.token),
        Err(Ok(Error::UnknownAccount))
    );
}

#[test]
fn only_the_owner_can_set_a_budget_and_the_change_is_announced() {
    let f = Fixture::strict();
    let (id, owner) = {
        f.env.mock_all_auths();
        let r = f.open();
        f.env.set_auths(&[]);
        r
    };
    let stranger = Address::generate(&f.env);
    let set = |who: &Address| {
        f.client
            .mock_auths(&[MockAuth {
                address: who,
                invoke: &MockAuthInvoke {
                    contract: &f.treasury,
                    fn_name: "set_outflow_budget",
                    args: (id, f.token.clone(), WINDOW, 75_i128).into_val(&f.env),
                    sub_invokes: &[],
                },
            }])
            .try_set_outflow_budget(&id, &f.token, &WINDOW, &75)
    };
    assert!(set(&stranger).is_err());
    assert!(set(&owner).is_ok());
    assert_eq!(
        f.env.events().all().filter_by_contract(&f.treasury),
        [OutflowBudgetUpdated {
            account_id: id,
            token: f.token.clone(),
            window_ledgers: WINDOW,
            max_amount: 75,
        }
        .to_xdr(&f.env, &f.treasury)]
    );
}

#[test]
fn pause_blocks_budget_changes_and_closed_accounts_cannot_set_one() {
    let f = Fixture::new();
    let (id, _) = f.open();
    f.client.pause();
    assert_eq!(
        f.client.try_set_outflow_budget(&id, &f.token, &WINDOW, &5),
        Err(Ok(Error::Paused))
    );
    f.client.unpause();
    f.client.close_account(&id);
    assert_eq!(
        f.client.try_set_outflow_budget(&id, &f.token, &WINDOW, &5),
        Err(Ok(Error::AccountClosed))
    );
}
