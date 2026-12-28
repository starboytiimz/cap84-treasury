//! Host-environment test suite. `Fixture` wires a treasury to a Stellar Asset
//! Contract so deposits exercise the real CAP-0084 `to_muxed_id` token path.

mod admin;
mod batch_and_receipts;
mod deposit;
mod invariants;
mod lifecycle;
mod nonconforming_token;
mod outflow_budget;
mod payout_controls;
mod policy;
mod registry;
mod settlements;
mod splits;
mod strkey_vectors;
mod withdraw;
mod xdr_vectors;

use soroban_sdk::{
    testutils::{Address as _, MuxedAddress as _},
    token::{StellarAssetClient, TokenClient},
    Address, Env, MuxedAddress,
};

use crate::{Treasury, TreasuryClient};

pub struct Fixture<'a> {
    pub env: Env,
    pub admin: Address,
    pub treasury: Address,
    pub client: TreasuryClient<'a>,
    pub token: Address,
    pub token_client: TokenClient<'a>,
    pub token_minter: StellarAssetClient<'a>,
}

impl<'a> Fixture<'a> {
    /// Fixture with every authorisation mocked; use `Fixture::strict` for
    /// tests that assert on exact authorisation.
    pub fn new() -> Self {
        let f = Self::strict();
        f.env.mock_all_auths();
        f
    }

    pub fn strict() -> Self {
        let env = Env::default();
        let admin = Address::generate(&env);
        let treasury = env.register(Treasury, (&admin,));
        let client = TreasuryClient::new(&env, &treasury);
        let issuer = Address::generate(&env);
        let token = env.register_stellar_asset_contract_v2(issuer).address();
        let token_client = TokenClient::new(&env, &token);
        let token_minter = StellarAssetClient::new(&env, &token);
        Fixture {
            env,
            admin,
            treasury,
            client,
            token,
            token_client,
            token_minter,
        }
    }

    /// `W...` destination for sub-account `id` of this treasury.
    pub fn w_address(&self, id: u64) -> MuxedAddress {
        MuxedAddress::new(self.treasury.clone(), id)
    }

    /// Opens a sub-account for a fresh owner.
    pub fn open(&self) -> (u64, Address) {
        let owner = Address::generate(&self.env);
        let id = self.client.open_account(&owner);
        (id, owner)
    }

    /// Funded depositor with `amount` of the fixture token.
    pub fn funded(&self, amount: i128) -> Address {
        let who = Address::generate(&self.env);
        self.token_minter.mint(&who, &amount);
        who
    }
}
