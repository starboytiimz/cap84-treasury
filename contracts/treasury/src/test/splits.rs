use proptest::prelude::*;
use soroban_sdk::{
    testutils::{Address as _, Events as _},
    vec, Address, Env, MuxedAddress, U256,
};

use super::Fixture;
use crate::{split, Error, SplitRule, SplitShare};

fn rule(env: &Env, first: u64, second: u64, fee: u64, first_bps: u32, fee_bps: u32) -> SplitRule {
    SplitRule {
        shares: vec![
            env,
            SplitShare {
                account_id: first,
                basis_points: first_bps,
            },
            SplitShare {
                account_id: second,
                basis_points: 10_000 - first_bps - fee_bps,
            },
        ],
        fee_account_id: (fee_bps > 0).then_some(fee),
        fee_basis_points: fee_bps,
    }
}

#[test]
fn split_executes_atomically_and_preserves_liability() {
    let f = Fixture::new();
    let (source, owner) = f.open();
    let (first, _) = f.open();
    let (second, _) = f.open();
    let (fee, _) = f.open();
    let payer = f.funded(101);
    f.client
        .deposit(&payer, &f.token, &f.w_address(source), &101);
    let rule = rule(&f.env, first, second, fee, 4_000, 500);
    f.client.set_split_rule(&source, &Some(rule.clone()));
    assert_eq!(f.client.split_rule(&source), Some(rule));
    let preview = f.client.quote_split(&source, &101);
    assert_eq!(preview.get(0).unwrap().amount, 5);
    assert_eq!(preview.get(1).unwrap().amount, 40);
    assert_eq!(preview.get(2).unwrap().amount, 56);
    assert_eq!(
        f.client.execute_split(&owner, &source, &f.token, &101),
        preview
    );
    assert_eq!(f.env.events().all().filter_by_contract(&f.token), []);
    assert_eq!(
        f.env
            .events()
            .all()
            .filter_by_contract(&f.treasury)
            .events()
            .len(),
        3
    );
    for leg in preview.iter() {
        assert_eq!(f.client.balance_of(&leg.account_id, &f.token), leg.amount);
        assert_eq!(f.client.account(&leg.account_id).active_token_count, 1);
    }
    assert_eq!(f.client.balance_of(&source, &f.token), 0);
    assert_eq!(f.client.account(&source).active_token_count, 0);
    assert_eq!(f.client.liability(&f.token), 101);
    assert_eq!(f.token_client.balance(&f.treasury), 101);
    f.client.close_account(&source);
    assert_eq!(f.client.split_rule(&source), None);
}

#[test]
fn split_validates_rules_and_enforces_custody_controls_before_any_debit() {
    let f = Fixture::new();
    let (source, owner) = f.open();
    let (first, _) = f.open();
    let (second, _) = f.open();
    let (fee, _) = f.open();
    let operator = Address::generate(&f.env);
    let stranger = Address::generate(&f.env);
    let payer = f.funded(100);
    f.client
        .deposit(&payer, &f.token, &f.w_address(source), &100);
    for invalid in [
        rule(&f.env, source, second, fee, 4_000, 500),
        rule(&f.env, first, first, fee, 4_000, 500),
        rule(&f.env, first, second, fee, 4_000, 1_001),
        rule(&f.env, first, second, first, 4_000, 500),
    ] {
        assert_eq!(
            f.client.try_set_split_rule(&source, &Some(invalid)),
            Err(Ok(Error::InvalidSplitRule))
        );
    }
    let valid = rule(&f.env, first, second, fee, 4_000, 500);
    f.client.set_split_rule(&source, &Some(valid));
    f.client.set_operator(&source, &Some(operator.clone()));
    f.client.set_operator_spend_limit(&source, &f.token, &50);
    assert_eq!(
        f.client
            .try_execute_split(&stranger, &source, &f.token, &10),
        Err(Ok(Error::NotAuthorized))
    );
    assert_eq!(
        f.client
            .try_execute_split(&operator, &source, &f.token, &51),
        Err(Ok(Error::OperatorSpendLimitExceeded))
    );
    assert_eq!(
        f.client.try_execute_split(&owner, &source, &f.token, &101),
        Err(Ok(Error::InsufficientBalance))
    );
    assert_eq!(
        f.client.try_execute_split(&owner, &source, &f.token, &0),
        Err(Ok(Error::InvalidAmount))
    );
    f.client.set_payout_allowlist_enabled(&source, &true);
    f.client
        .add_payout_destination(&source, &f.w_address(first));
    f.client
        .add_payout_destination(&source, &f.w_address(second));
    assert_eq!(
        f.client.try_execute_split(&owner, &source, &f.token, &50),
        Err(Ok(Error::PayoutDestinationNotAllowed))
    );
    f.client.add_payout_destination(&source, &f.w_address(fee));
    f.client.freeze_account(&second);
    assert_eq!(
        f.client.try_execute_split(&owner, &source, &f.token, &50),
        Err(Ok(Error::AccountFrozen))
    );
    f.client.unfreeze_account(&second);
    f.client.pause();
    assert_eq!(
        f.client.try_execute_split(&owner, &source, &f.token, &50),
        Err(Ok(Error::Paused))
    );
    assert_eq!(
        f.client.try_set_split_rule(&source, &None),
        Err(Ok(Error::Paused))
    );
    f.client.unpause();
    assert_eq!(f.client.balance_of(&source, &f.token), 100);
    for id in [first, second, fee] {
        assert_eq!(f.client.balance_of(&id, &f.token), 0);
    }

    f.env.mock_auths(&[]);
    assert!(f.client.try_set_split_rule(&source, &None).is_err());
    assert!(f
        .client
        .try_execute_split(&owner, &source, &f.token, &50)
        .is_err());
    f.env.mock_all_auths();
    f.client.execute_split(&operator, &source, &f.token, &50);
    assert_eq!(f.client.balance_of(&source, &f.token), 50);
    f.client.transfer_account(&source, &stranger);
    assert_eq!(f.client.split_rule(&source), None);
    assert_eq!(
        f.client
            .try_execute_split(&stranger, &source, &f.token, &10),
        Err(Ok(Error::SplitRuleMissing))
    );
}

#[test]
fn split_quote_handles_fee_and_amount_boundaries() {
    let f = Fixture::new();
    let (source, _) = f.open();
    let (first, _) = f.open();
    let (second, _) = f.open();
    let (fee, _) = f.open();
    let valid = rule(&f.env, first, second, fee, 4_000, 1_000);
    f.client.set_split_rule(&source, &Some(valid.clone()));
    let tiny = f.client.quote_split(&source, &1);
    assert_eq!(tiny.get(0).unwrap().amount, 0);
    assert_eq!(tiny.get(1).unwrap().amount, 0);
    assert_eq!(tiny.get(2).unwrap().amount, 1);
    let large = f.client.quote_split(&source, &i128::MAX);
    assert_eq!(large.iter().map(|leg| leg.amount).sum::<i128>(), i128::MAX);
    assert_eq!(large.get(0).unwrap().amount, i128::MAX / 10);
    assert_eq!(
        f.client.try_quote_split(&source, &i128::MIN),
        Err(Ok(Error::InvalidAmount))
    );

    let mut invalid = valid.clone();
    invalid.fee_account_id = None;
    assert_eq!(
        f.client.try_set_split_rule(&source, &Some(invalid)),
        Err(Ok(Error::InvalidSplitRule))
    );
    let mut invalid = valid.clone();
    invalid.shares = vec![&f.env];
    assert_eq!(
        f.client.try_set_split_rule(&source, &Some(invalid)),
        Err(Ok(Error::InvalidSplitRule))
    );
    let mut invalid = valid.clone();
    invalid.shares = vec![
        &f.env,
        SplitShare {
            account_id: first,
            basis_points: 3_999,
        },
    ];
    assert_eq!(
        f.client.try_set_split_rule(&source, &Some(invalid)),
        Err(Ok(Error::InvalidSplitRule))
    );
    assert_eq!(f.client.split_rule(&source), Some(valid));
}

#[test]
fn split_accepts_maximum_recipient_count_and_rejects_extra_leg() {
    let f = Fixture::new();
    let (source, owner) = f.open();
    let mut shares = soroban_sdk::Vec::new(&f.env);
    for index in 0..crate::storage::MAX_BATCH_SIZE {
        let (account_id, _) = f.open();
        shares.push_back(SplitShare {
            account_id,
            basis_points: if index == 31 { 700 } else { 300 },
        });
    }
    let valid = SplitRule {
        shares,
        fee_account_id: None,
        fee_basis_points: 0,
    };
    f.client.set_split_rule(&source, &Some(valid.clone()));
    let (extra, _) = f.open();
    let mut invalid = valid.clone();
    invalid.fee_account_id = Some(extra);
    invalid.fee_basis_points = 1;
    assert_eq!(
        f.client.try_set_split_rule(&source, &Some(invalid)),
        Err(Ok(Error::InvalidSplitRule))
    );
    let payer = f.funded(10_000);
    f.client
        .deposit(&payer, &f.token, &f.w_address(source), &10_000);
    let result = f.client.execute_split(&owner, &source, &f.token, &10_000);
    assert_eq!(result.len(), crate::storage::MAX_BATCH_SIZE);
    for leg in result.iter() {
        assert_eq!(f.client.balance_of(&leg.account_id, &f.token), leg.amount);
    }
    assert_eq!(f.client.liability(&f.token), 10_000);
    assert_eq!(f.client.balance_of(&source, &f.token), 0);
}

#[test]
fn sweep_limit_preserves_attributed_balances_and_requires_admin_auth() {
    let f = Fixture::new();
    let (source, _) = f.open();
    let payer = f.funded(100);
    f.client
        .deposit(&payer, &f.token, &f.w_address(source), &60);
    f.token_client.transfer(&payer, &f.w_address(source), &40);
    let recipient = MuxedAddress::from(Address::generate(&f.env));
    assert_eq!(f.client.sweep_limit(&f.token), 0);
    assert_eq!(
        f.client.try_set_sweep_limit(&f.token, &-1),
        Err(Ok(Error::InvalidSpendLimit))
    );
    f.env.mock_auths(&[]);
    assert!(f.client.try_set_sweep_limit(&f.token, &10).is_err());
    f.env.mock_all_auths();
    f.client.pause();
    f.client.set_sweep_limit(&f.token, &10);
    assert_eq!(
        f.client.try_sweep_unattributed(&f.token, &recipient, &10),
        Err(Ok(Error::Paused))
    );
    f.client.unpause();
    assert_eq!(
        f.client.try_sweep_unattributed(&f.token, &recipient, &11),
        Err(Ok(Error::SweepLimitExceeded))
    );
    assert_eq!(f.client.sweep_unattributed(&f.token, &recipient, &10), 30);
    f.client.set_sweep_limit(&f.token, &0);
    assert_eq!(
        f.client.try_sweep_unattributed(&f.token, &recipient, &31),
        Err(Ok(Error::InsufficientUnattributed))
    );
    assert_eq!(f.client.sweep_unattributed(&f.token, &recipient, &30), 0);
    assert_eq!(f.client.balance_of(&source, &f.token), 60);
    assert_eq!(f.client.liability(&f.token), 60);
    assert_eq!(f.token_client.balance(&f.treasury), 60);
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, failure_persistence: None, .. ProptestConfig::default() })]
    #[test]
    fn full_range_split_matches_wide_integer_oracle(amount in 1i128..=i128::MAX, first in 1u32..9_000, fee in 0u32..=1_000) {
        let env = Env::default();
        let rule = rule(&env, 2, 3, 4, first, fee);
        let allocations = split::allocate(&env, &rule, amount).unwrap();
        let wide = U256::from_u128(&env, amount as u128);
        let denominator = U256::from_u128(&env, 10_000);
        let expected = |bps: u32| wide.mul(&U256::from_u128(&env, bps.into())).div(&denominator).to_u128().unwrap() as i128;
        let mut total = 0i128;
        for leg in allocations.iter() {
            prop_assert!(leg.amount >= 0);
            let want = match leg.account_id {
                2 => expected(first),
                3 => amount - expected(first) - expected(fee),
                4 => expected(fee),
                _ => unreachable!(),
            };
            prop_assert_eq!(leg.amount, want);
            total += leg.amount;
        }
        prop_assert_eq!(total, amount);
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 32, failure_persistence: None, .. ProptestConfig::default() })]
    #[test]
    fn randomized_host_settlements_conserve_tokens(amount in 1i128..1_000_000, first_bps in 1u32..9_000, fee_bps in 0u32..=1_000) {
        let f = Fixture::new();
        let (source, owner) = f.open();
        let (first, _) = f.open();
        let (second, _) = f.open();
        let (fee, _) = f.open();
        let payer = f.funded(amount);
        f.client.deposit(&payer, &f.token, &f.w_address(source), &amount);
        f.client.set_split_rule(&source, &Some(rule(&f.env, first, second, fee, first_bps, fee_bps)));
        let allocations = f.client.execute_split(&owner, &source, &f.token, &amount);
        let expected_first = amount * i128::from(first_bps) / 10_000;
        let expected_fee = amount * i128::from(fee_bps) / 10_000;
        let expected_second = amount - expected_first - expected_fee;
        prop_assert_eq!(allocations.iter().map(|leg| leg.amount).sum::<i128>(), amount);
        for (id, expected) in [(source, 0), (first, expected_first), (second, expected_second), (fee, expected_fee)] {
            prop_assert_eq!(f.client.balance_of(&id, &f.token), expected);
            prop_assert_eq!(f.client.account(&id).active_token_count, u32::from(expected > 0));
        }
        prop_assert_eq!(f.client.liability(&f.token), amount);
        prop_assert_eq!(f.token_client.balance(&f.treasury), amount);
    }
}
