//! System-wide conservation, solvency, active-token counter, owner-directory
//! bijectivity, pause matrix, TTL extension and CAP-0084 auth-tree invariants.

use std::collections::{BTreeMap, BTreeSet};
use std::vec::Vec as StdVec;

use soroban_sdk::{
    testutils::{
        storage::{Instance as _, Persistent as _},
        Address as _, Ledger as _, MockAuth, MockAuthInvoke, MuxedAddress as _,
    },
    token::{StellarAssetClient, TokenClient},
    vec, Address, BytesN, IntoVal, MuxedAddress, String,
};

use super::Fixture;
use crate::{
    AccountStatus, AttributionItem, DataKey, Error, MuxedDeposit, Payout, RefAttributionItem,
    TokenConfig,
};

const DAY_IN_LEDGERS: u32 = 17_280;

/// Deterministic `xorshift64` generator so stateful model runs are 100%
/// reproducible without external crate dependencies.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn pick(&mut self, upper: usize) -> usize {
        (self.next_u64() as usize) % upper
    }

    fn amount(&mut self, min: i128, max: i128) -> i128 {
        min + (self.next_u64() as i128).abs() % (max - min + 1)
    }
}

#[derive(Clone)]
struct ShadowAccount {
    owner_idx: usize,
    operator: Option<Address>,
    status: AccountStatus,
}

#[test]
fn stateful_multi_token_conservation_and_solvency_model() {
    let f = Fixture::new();

    // Three distinct SEP-41 Stellar Asset Contracts.
    let tok_b = f
        .env
        .register_stellar_asset_contract_v2(Address::generate(&f.env))
        .address();
    let tok_c = f
        .env
        .register_stellar_asset_contract_v2(Address::generate(&f.env))
        .address();
    let tokens = [f.token.clone(), tok_b.clone(), tok_c.clone()];
    let token_clients = [
        TokenClient::new(&f.env, &tokens[0]),
        TokenClient::new(&f.env, &tokens[1]),
        TokenClient::new(&f.env, &tokens[2]),
    ];
    let minters = [
        StellarAssetClient::new(&f.env, &tokens[0]),
        StellarAssetClient::new(&f.env, &tokens[1]),
        StellarAssetClient::new(&f.env, &tokens[2]),
    ];

    let owners: [Address; 5] = core::array::from_fn(|_| Address::generate(&f.env));
    let external_payer = Address::generate(&f.env);
    for minter in &minters {
        minter.mint(&external_payer, &100_000_000);
    }
    let sink = Address::generate(&f.env);

    let mut shadow_accounts: BTreeMap<u64, ShadowAccount> = BTreeMap::new();
    let mut shadow_balances: BTreeMap<(u64, usize), i128> = BTreeMap::new();
    let mut shadow_unattributed = [0_i128; 3];

    // Seed 6 initial sub-accounts across owners.
    for i in 0..6 {
        let owner_idx = i % owners.len();
        let id = if i % 2 == 0 {
            let label = String::from_str(&f.env, &std::format!("acct-seed-{i}"));
            f.client.open_account_labeled(&owners[owner_idx], &label)
        } else {
            f.client.open_account(&owners[owner_idx])
        };
        shadow_accounts.insert(
            id,
            ShadowAccount {
                owner_idx,
                operator: None,
                status: AccountStatus::Active,
            },
        );
    }

    let mut rng = Rng::new(0xCA98_4030_2026_1222);

    for step in 0..120 {
        let action = rng.pick(10);
        let max_id = shadow_accounts.len() as u64;
        let id = (rng.pick(max_id as usize) as u64) + 1;
        let tok_idx = rng.pick(tokens.len());
        let token = &tokens[tok_idx];

        match action {
            // 0: open a new sub-account
            0 if shadow_accounts.len() < 18 => {
                let owner_idx = rng.pick(owners.len());
                let new_id = f.client.open_account(&owners[owner_idx]);
                shadow_accounts.insert(
                    new_id,
                    ShadowAccount {
                        owner_idx,
                        operator: None,
                        status: AccountStatus::Active,
                    },
                );
            }
            // 1: interactive CAP-0084 `W...` deposit
            1 => {
                let amt = rng.amount(10, 5_000);
                let status = shadow_accounts[&id].status;
                let res = f
                    .client
                    .try_deposit(&external_payer, token, &f.w_address(id), &amt);
                match status {
                    AccountStatus::Active => {
                        let new_bal = res.unwrap().unwrap();
                        let entry = shadow_balances.entry((id, tok_idx)).or_insert(0);
                        *entry += amt;
                        assert_eq!(new_bal, *entry, "step {step}");
                    }
                    AccountStatus::Frozen => assert_eq!(res, Err(Ok(Error::AccountFrozen))),
                    AccountStatus::Closed => assert_eq!(res, Err(Ok(Error::AccountClosed))),
                }
            }
            // 2: plain SEP-41 transfer to `W...` + admin `attribute` or `attribute_batch`
            2 => {
                let amt = rng.amount(5, 2_000);
                token_clients[tok_idx].transfer(&external_payer, &f.w_address(id), &amt);
                shadow_unattributed[tok_idx] += amt;

                let status = shadow_accounts[&id].status;
                if rng.pick(2) == 0 {
                    let res = f.client.try_attribute(token, &id, &amt);
                    match status {
                        AccountStatus::Active | AccountStatus::Frozen => {
                            let new_bal = res.unwrap().unwrap();
                            shadow_unattributed[tok_idx] -= amt;
                            let entry = shadow_balances.entry((id, tok_idx)).or_insert(0);
                            *entry += amt;
                            assert_eq!(new_bal, *entry);
                        }
                        AccountStatus::Closed => {
                            assert_eq!(res, Err(Ok(Error::AccountClosed)));
                        }
                    }
                } else {
                    let half = amt / 2;
                    if half > 0 {
                        let items = vec![
                            &f.env,
                            AttributionItem {
                                account_id: id,
                                amount: half,
                            },
                            AttributionItem {
                                account_id: id,
                                amount: amt - half,
                            },
                        ];
                        let res = f.client.try_attribute_batch(token, &items);
                        match status {
                            AccountStatus::Active | AccountStatus::Frozen => {
                                assert_eq!(res, Ok(Ok(amt)));
                                shadow_unattributed[tok_idx] -= amt;
                                *shadow_balances.entry((id, tok_idx)).or_insert(0) += amt;
                            }
                            AccountStatus::Closed => {
                                assert_eq!(res, Err(Ok(Error::AccountClosed)));
                            }
                        }
                    }
                }
            }
            // 3: internal `W...` transfer between two sub-accounts
            3 => {
                let to_id = (rng.pick(max_id as usize) as u64) + 1;
                let cur = *shadow_balances.get(&(id, tok_idx)).unwrap_or(&0);
                let amt = if cur > 0 { rng.amount(1, cur) } else { 25 };
                let acc = shadow_accounts[&id].clone();
                let caller = acc
                    .operator
                    .clone()
                    .unwrap_or_else(|| owners[acc.owner_idx].clone());
                let res =
                    f.client
                        .try_transfer_internal(&caller, &id, token, &f.w_address(to_id), &amt);
                if id == to_id {
                    assert_eq!(res, Err(Ok(Error::SelfTransfer)));
                } else if acc.status != AccountStatus::Active
                    || shadow_accounts[&to_id].status != AccountStatus::Active
                {
                    assert!(res.is_err());
                } else if amt > cur {
                    assert_eq!(res, Err(Ok(Error::InsufficientBalance)));
                } else {
                    let (new_from, new_to) = res.unwrap().unwrap();
                    *shadow_balances.entry((id, tok_idx)).or_insert(0) -= amt;
                    *shadow_balances.entry((to_id, tok_idx)).or_insert(0) += amt;
                    assert_eq!(new_from, shadow_balances[&(id, tok_idx)]);
                    assert_eq!(new_to, shadow_balances[&(to_id, tok_idx)]);
                }
            }
            // 4: single or batch withdrawal (via owner or operator)
            4 => {
                let cur = *shadow_balances.get(&(id, tok_idx)).unwrap_or(&0);
                let acc = shadow_accounts[&id].clone();
                let caller = acc
                    .operator
                    .clone()
                    .unwrap_or_else(|| owners[acc.owner_idx].clone());
                if cur > 1 && rng.pick(2) == 0 {
                    let leg1 = rng.amount(1, cur - 1);
                    let leg2 = cur - leg1;
                    let payouts = vec![
                        &f.env,
                        Payout {
                            to: MuxedAddress::from(sink.clone()),
                            amount: leg1,
                        },
                        Payout {
                            to: MuxedAddress::new(sink.clone(), step as u64 + 100),
                            amount: leg2,
                        },
                    ];
                    let res = f.client.try_withdraw_batch(&caller, &id, token, &payouts);
                    if acc.status == AccountStatus::Active {
                        assert_eq!(res, Ok(Ok(0)));
                        shadow_balances.insert((id, tok_idx), 0);
                    } else {
                        assert!(res.is_err());
                    }
                } else {
                    let amt = if cur > 0 { rng.amount(1, cur) } else { 10 };
                    let res = f.client.try_withdraw_as(&caller, &id, token, &sink, &amt);
                    if acc.status != AccountStatus::Active {
                        assert!(res.is_err());
                    } else if amt > cur {
                        assert_eq!(res, Err(Ok(Error::InsufficientBalance)));
                    } else {
                        let rem = res.unwrap().unwrap();
                        *shadow_balances.entry((id, tok_idx)).or_insert(0) -= amt;
                        assert_eq!(rem, shadow_balances[&(id, tok_idx)]);
                    }
                }
            }
            // 5: sweep unattributed pool when positive
            5 => {
                let avail = shadow_unattributed[tok_idx];
                if avail > 0 {
                    let amt = rng.amount(1, avail);
                    let rem = f.client.sweep_unattributed(token, &sink, &amt);
                    shadow_unattributed[tok_idx] -= amt;
                    assert_eq!(rem, shadow_unattributed[tok_idx]);
                } else {
                    assert_eq!(
                        f.client.try_sweep_unattributed(token, &sink, &1),
                        Err(Ok(Error::InsufficientUnattributed))
                    );
                }
            }
            // 6: set or clear delegated operator
            6 => {
                let next_op = if rng.pick(2) == 0 {
                    Some(Address::generate(&f.env))
                } else {
                    None
                };
                let res = f.client.try_set_operator(&id, &next_op);
                if shadow_accounts[&id].status == AccountStatus::Active {
                    assert!(res.is_ok());
                    shadow_accounts.get_mut(&id).unwrap().operator = next_op;
                } else {
                    assert!(res.is_err());
                }
            }
            // 7: transfer sub-account ownership
            7 => {
                let new_owner_idx = rng.pick(owners.len());
                let cur_owner_idx = shadow_accounts[&id].owner_idx;
                let res = f.client.try_transfer_account(&id, &owners[new_owner_idx]);
                if shadow_accounts[&id].status != AccountStatus::Active {
                    assert!(res.is_err());
                } else if new_owner_idx == cur_owner_idx {
                    assert_eq!(res, Err(Ok(Error::SameOwner)));
                } else {
                    assert!(res.is_ok());
                    let entry = shadow_accounts.get_mut(&id).unwrap();
                    entry.owner_idx = new_owner_idx;
                    entry.operator = None;
                }
            }
            // 8: freeze or unfreeze sub-account
            8 => {
                let status = shadow_accounts[&id].status;
                if rng.pick(2) == 0 {
                    let res = f.client.try_freeze_account(&id);
                    if status == AccountStatus::Closed {
                        assert_eq!(res, Err(Ok(Error::AccountClosed)));
                    } else {
                        assert!(res.is_ok());
                        shadow_accounts.get_mut(&id).unwrap().status = AccountStatus::Frozen;
                    }
                } else {
                    let res = f.client.try_unfreeze_account(&id);
                    if status == AccountStatus::Closed {
                        assert_eq!(res, Err(Ok(Error::AccountClosed)));
                    } else {
                        assert!(res.is_ok());
                        shadow_accounts.get_mut(&id).unwrap().status = AccountStatus::Active;
                    }
                }
            }
            // 9 / fallback: attempt to close sub-account
            _ => {
                let has_nonzero =
                    (0..tokens.len()).any(|t| *shadow_balances.get(&(id, t)).unwrap_or(&0) > 0);
                let status = shadow_accounts[&id].status;
                let res = f.client.try_close_account(&id);
                if status == AccountStatus::Frozen {
                    assert_eq!(res, Err(Ok(Error::AccountFrozen)));
                } else if status == AccountStatus::Closed {
                    assert_eq!(res, Err(Ok(Error::AccountClosed)));
                } else if has_nonzero {
                    assert_eq!(res, Err(Ok(Error::NonZeroBalance)));
                } else {
                    assert!(res.is_ok());
                    let entry = shadow_accounts.get_mut(&id).unwrap();
                    entry.status = AccountStatus::Closed;
                    entry.operator = None;
                }
            }
        }

        // --- Assert all 6 global invariants after every step ---
        let total_accounts = f.client.account_count();
        assert_eq!(total_accounts, shadow_accounts.len() as u64, "step {step}");

        let all_tokens_vec = vec![
            &f.env,
            tokens[0].clone(),
            tokens[1].clone(),
            tokens[2].clone(),
        ];
        for (&acct_id, shadow_acc) in &shadow_accounts {
            let onchain = f.client.account(&acct_id);
            assert_eq!(onchain.owner, owners[shadow_acc.owner_idx], "step {step}");
            assert_eq!(onchain.operator, shadow_acc.operator, "step {step}");
            assert_eq!(onchain.status, shadow_acc.status, "step {step}");

            let batch_bals = f.client.balances_of(&acct_id, &all_tokens_vec);
            let mut expected_active_tokens = 0_u32;
            for (t_idx, tok) in tokens.iter().enumerate() {
                let expected_bal = *shadow_balances.get(&(acct_id, t_idx)).unwrap_or(&0);
                if expected_bal > 0 {
                    expected_active_tokens += 1;
                }
                assert_eq!(
                    f.client.balance_of(&acct_id, tok),
                    expected_bal,
                    "step {step} acct {acct_id} tok {t_idx}"
                );
                assert_eq!(batch_bals.get(t_idx as u32).unwrap(), expected_bal);
            }
            assert_eq!(
                onchain.active_token_count, expected_active_tokens,
                "step {step} acct {acct_id} active_token_count"
            );
        }

        // Conservation & Solvency across all 3 tokens.
        for (t_idx, tok) in tokens.iter().enumerate() {
            let expected_liability: i128 = shadow_accounts
                .keys()
                .map(|&acct_id| *shadow_balances.get(&(acct_id, t_idx)).unwrap_or(&0))
                .sum();
            let liability = f.client.liability(tok);
            let unattributed = f.client.unattributed(tok);
            let held = token_clients[t_idx].balance(&f.treasury);

            assert_eq!(
                liability, expected_liability,
                "step {step} liability {t_idx}"
            );
            assert_eq!(
                unattributed, shadow_unattributed[t_idx],
                "step {step} unattributed {t_idx}"
            );
            assert!(unattributed >= 0, "step {step}");
            assert_eq!(
                held,
                liability + unattributed,
                "step {step} solvency {t_idx}"
            );
        }

        // Owner index bijectivity: disjoint union == 1..=total_accounts.
        let mut seen_ids = BTreeSet::new();
        for (o_idx, owner) in owners.iter().enumerate() {
            let listed = f.client.owner_accounts(owner);
            for acct_id in listed.iter() {
                assert!(
                    seen_ids.insert(acct_id),
                    "duplicate account {acct_id} in owner index at step {step}"
                );
                assert_eq!(shadow_accounts[&acct_id].owner_idx, o_idx, "step {step}");
            }
        }
        assert_eq!(seen_ids.len(), total_accounts as usize, "step {step}");

        // Paginated directory view in pages of 4 matches every account sequentially.
        let mut cursor = 1_u64;
        let mut collected = StdVec::new();
        loop {
            let page = f.client.accounts_page(&cursor, &4);
            if page.is_empty() {
                break;
            }
            for item in page.iter() {
                collected.push(item.id);
                cursor = item.id + 1;
            }
        }
        let expected_ids: StdVec<u64> = (1..=total_accounts).collect();
        assert_eq!(collected, expected_ids, "step {step}");
    }
}

#[test]
fn pause_matrix_blocks_all_fourteen_settlement_paths_and_permits_incident_controls() {
    let f = Fixture::new();
    let (a, owner_a) = f.open();
    let (b, _) = f.open();
    let (empty, _) = f.open();
    let payer = f.funded(1_000);
    f.client.deposit(&payer, &f.token, &f.w_address(a), &400);
    f.token_client.transfer(&payer, &f.w_address(b), &100);

    f.client.pause();
    assert!(f.client.is_paused());

    let sink = Address::generate(&f.env);
    let label = String::from_str(&f.env, "paused-test");

    // Every user & settlement state-changing path rejects with `Error::Paused`.
    assert_eq!(f.client.try_open_account(&owner_a), Err(Ok(Error::Paused)));
    assert_eq!(
        f.client.try_open_account_labeled(&owner_a, &label),
        Err(Ok(Error::Paused))
    );
    assert_eq!(
        f.client.try_transfer_account(&a, &sink),
        Err(Ok(Error::Paused))
    );
    assert_eq!(
        f.client.try_set_account_label(&a, &Some(label)),
        Err(Ok(Error::Paused))
    );
    assert_eq!(
        f.client.try_set_operator(&a, &Some(sink.clone())),
        Err(Ok(Error::Paused))
    );
    assert_eq!(
        f.client.try_set_payout_allowlist_enabled(&a, &true),
        Err(Ok(Error::Paused))
    );
    assert_eq!(
        f.client.try_add_payout_destination(&a, &sink),
        Err(Ok(Error::Paused))
    );
    assert_eq!(
        f.client.try_remove_payout_destination(&a, &sink),
        Err(Ok(Error::Paused))
    );
    assert_eq!(
        f.client.try_clear_payout_destinations(&a),
        Err(Ok(Error::Paused))
    );
    assert_eq!(
        f.client.try_set_operator_spend_limit(&a, &f.token, &100),
        Err(Ok(Error::Paused))
    );
    assert_eq!(f.client.try_close_account(&empty), Err(Ok(Error::Paused)));
    assert_eq!(
        f.client.try_deposit(&payer, &f.token, &f.w_address(a), &10),
        Err(Ok(Error::Paused))
    );
    assert_eq!(
        f.client.try_deposit_batch(
            &payer,
            &f.token,
            &vec![
                &f.env,
                MuxedDeposit {
                    to: f.w_address(a),
                    amount: 10,
                },
            ],
        ),
        Err(Ok(Error::Paused))
    );
    assert_eq!(
        f.client.try_withdraw(&a, &f.token, &sink, &10),
        Err(Ok(Error::Paused))
    );
    assert_eq!(
        f.client.try_withdraw_as(&owner_a, &a, &f.token, &sink, &10),
        Err(Ok(Error::Paused))
    );
    assert_eq!(
        f.client.try_withdraw_batch(
            &owner_a,
            &a,
            &f.token,
            &vec![
                &f.env,
                Payout {
                    to: MuxedAddress::from(sink.clone()),
                    amount: 10,
                },
            ],
        ),
        Err(Ok(Error::Paused))
    );
    assert_eq!(
        f.client
            .try_transfer_internal(&owner_a, &a, &f.token, &f.w_address(b), &10),
        Err(Ok(Error::Paused))
    );
    assert_eq!(
        f.client.try_attribute(&f.token, &b, &10),
        Err(Ok(Error::Paused))
    );
    assert_eq!(
        f.client.try_attribute_batch(
            &f.token,
            &vec![
                &f.env,
                AttributionItem {
                    account_id: b,
                    amount: 10,
                },
            ],
        ),
        Err(Ok(Error::Paused))
    );
    let sample_ref = BytesN::from_array(&f.env, &[7u8; 32]);
    assert_eq!(
        f.client
            .try_attribute_with_ref(&f.token, &sample_ref, &b, &10),
        Err(Ok(Error::Paused))
    );
    assert_eq!(
        f.client.try_attribute_batch_with_ref(
            &f.token,
            &vec![
                &f.env,
                RefAttributionItem {
                    external_ref: sample_ref,
                    account_id: b,
                    amount: 10,
                },
            ],
        ),
        Err(Ok(Error::Paused))
    );
    assert_eq!(
        f.client.try_sweep_unattributed(&f.token, &sink, &10),
        Err(Ok(Error::Paused))
    );

    // Emergency admin controls still execute cleanly while paused.
    f.client.freeze_account(&a);
    assert_eq!(f.client.account(&a).status, AccountStatus::Frozen);
    f.client.set_allowlist_enabled(&true);
    f.client.configure_token(
        &f.token,
        &TokenConfig {
            allowed: true,
            min_deposit: 25,
            max_deposit: 5_000,
        },
    );
    let next_admin = Address::generate(&f.env);
    f.client.propose_admin(&next_admin);
    f.client.accept_admin();
    assert_eq!(f.client.admin(), next_admin);
    f.client.unfreeze_account(&a);
    f.client.unpause();
    assert!(!f.client.is_paused());
}

#[test]
fn persistent_and_instance_entries_extend_ttl_across_ledger_advances() {
    let f = Fixture::new();
    let owner = Address::generate(&f.env);
    let id = f.client.open_account(&owner);
    f.client.configure_token(
        &f.token,
        &TokenConfig {
            allowed: true,
            min_deposit: 1,
            max_deposit: 0,
        },
    );
    let payer = f.funded(500);
    f.client.deposit(&payer, &f.token, &f.w_address(id), &500);

    let read_ttls = || {
        f.env.as_contract(&f.treasury, || {
            let inst = f.env.storage().instance().get_ttl();
            let acct = f.env.storage().persistent().get_ttl(&DataKey::Account(id));
            let owners_idx = f
                .env
                .storage()
                .persistent()
                .get_ttl(&DataKey::OwnerAccounts(owner.clone()));
            let bal = f
                .env
                .storage()
                .persistent()
                .get_ttl(&DataKey::Balance(id, f.token.clone()));
            let liab = f
                .env
                .storage()
                .persistent()
                .get_ttl(&DataKey::Liability(f.token.clone()));
            let cfg = f
                .env
                .storage()
                .persistent()
                .get_ttl(&DataKey::TokenConfig(f.token.clone()));
            (inst, acct, owners_idx, bal, liab, cfg)
        })
    };

    let initial = read_ttls();
    assert!(initial.0 >= 60 * DAY_IN_LEDGERS);
    assert!(initial.1 >= 180 * DAY_IN_LEDGERS);
    assert!(initial.3 >= 180 * DAY_IN_LEDGERS);

    // Advance 45 days in ledgers so remaining TTL drops below both thresholds
    // (instance threshold = 30d, persistent threshold = 150d).
    f.env.ledger().with_mut(|li| {
        li.sequence_number += 45 * DAY_IN_LEDGERS;
    });

    let decayed = read_ttls();
    assert!(decayed.0 < 30 * DAY_IN_LEDGERS);
    assert!(decayed.1 < 150 * DAY_IN_LEDGERS);
    assert!(decayed.3 < 150 * DAY_IN_LEDGERS);

    // Touching read/write paths re-extends every TTL back to target horizons.
    let _ = f.client.account(&id);
    let _ = f.client.owner_accounts(&owner);
    let _ = f.client.balance_of(&id, &f.token);
    let _ = f.client.liability(&f.token);
    let _ = f.client.token_config(&f.token);
    f.client.set_account_label(&id, &None);

    let bumped = read_ttls();
    assert_eq!(bumped.0, 60 * DAY_IN_LEDGERS);
    assert_eq!(bumped.1, 180 * DAY_IN_LEDGERS);
    assert_eq!(bumped.2, 180 * DAY_IN_LEDGERS);
    assert_eq!(bumped.3, 180 * DAY_IN_LEDGERS);
    assert_eq!(bumped.4, 180 * DAY_IN_LEDGERS);
    assert_eq!(bumped.5, 180 * DAY_IN_LEDGERS);
}

#[test]
fn cap84_auth_tree_binds_exact_muxed_routing_id_and_scopes_operators_per_account() {
    let f = Fixture::strict();
    f.env.mock_all_auths();

    // Same owner opens two sub-accounts (`alice_sub` and `bob_sub`), appointing
    // `operator_a` ONLY on `alice_sub`.
    let shared_owner = Address::generate(&f.env);
    let alice_sub = f.client.open_account(&shared_owner);
    let bob_sub = f.client.open_account(&shared_owner);
    let operator_a = Address::generate(&f.env);
    f.client.set_operator(&alice_sub, &Some(operator_a.clone()));

    let payer = f.funded(400);
    f.client
        .deposit(&payer, &f.token, &f.w_address(bob_sub), &200);

    // 1. Payer signs a CAP-0084 deposit specifically routed to `W(treasury, alice_sub)`.
    //    A relayer attempting to substitute `W(treasury, bob_sub)` or a different
    //    amount must be rejected by Soroban's host auth verification.
    let signed_dest = f.w_address(alice_sub);
    let tampered_dest = f.w_address(bob_sub);
    let signed_invoke = MockAuthInvoke {
        contract: &f.treasury,
        fn_name: "deposit",
        args: (
            payer.clone(),
            f.token.clone(),
            signed_dest.clone(),
            100_i128,
        )
            .into_val(&f.env),
        sub_invokes: &[MockAuthInvoke {
            contract: &f.token,
            fn_name: "transfer",
            args: (payer.clone(), signed_dest.clone(), 100_i128).into_val(&f.env),
            sub_invokes: &[],
        }],
    };

    f.env.mock_auths(&[MockAuth {
        address: &payer,
        invoke: &signed_invoke,
    }]);
    assert!(
        f.client
            .try_deposit(&payer, &f.token, &tampered_dest, &100)
            .is_err(),
        "relayer must not be able to swap the W... routing id under payer signature"
    );
    assert_eq!(f.client.balance_of(&bob_sub, &f.token), 200);

    // Using the exact signed `W(treasury, alice_sub)` destination succeeds.
    f.env.mock_auths(&[MockAuth {
        address: &payer,
        invoke: &signed_invoke,
    }]);
    assert_eq!(f.client.deposit(&payer, &f.token, &signed_dest, &100), 100);

    // 2. `operator_a` is delegated on `alice_sub`, NOT on sibling `bob_sub`
    //    (even though both share `shared_owner`).
    let sink = Address::generate(&f.env);
    f.env.mock_auths(&[MockAuth {
        address: &operator_a,
        invoke: &MockAuthInvoke {
            contract: &f.treasury,
            fn_name: "withdraw_as",
            args: (
                operator_a.clone(),
                bob_sub,
                f.token.clone(),
                MuxedAddress::from(sink.clone()),
                50_i128,
            )
                .into_val(&f.env),
            sub_invokes: &[],
        },
    }]);
    assert_eq!(
        f.client
            .try_withdraw_as(&operator_a, &bob_sub, &f.token, &sink, &50),
        Err(Ok(Error::NotAuthorized))
    );

    // 3. Revoking `operator_a` on `alice_sub` immediately cuts off `transfer_internal` too.
    f.env.mock_all_auths();
    f.client.set_operator(&alice_sub, &None);

    f.env.mock_auths(&[MockAuth {
        address: &operator_a,
        invoke: &MockAuthInvoke {
            contract: &f.treasury,
            fn_name: "transfer_internal",
            args: (
                operator_a.clone(),
                alice_sub,
                f.token.clone(),
                tampered_dest.clone(),
                10_i128,
            )
                .into_val(&f.env),
            sub_invokes: &[],
        },
    }]);
    assert_eq!(
        f.client
            .try_transfer_internal(&operator_a, &alice_sub, &f.token, &tampered_dest, &10,),
        Err(Ok(Error::NotAuthorized))
    );
}
