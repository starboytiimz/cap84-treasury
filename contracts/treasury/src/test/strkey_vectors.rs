//! Cross-implementation vectors. `packages/sdk/test/vectors.ts` asserts the
//! same strings against the TypeScript codec, so the host's strkey encoding
//! and the SDK's cannot drift apart unnoticed.

use soroban_sdk::{testutils::MuxedAddress as _, Address, Env, MuxedAddress, String};

pub const ZERO_CONTRACT: &str = "CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAABSC4";
pub const PATTERN_CONTRACT: &str = "CAAQQDYWDUSCWMRZIBDU4VK4MNVHC6D7Q2GZJG5CVGYLPPWFZTJ5U2RQ";

pub const VECTORS: [(&str, u64, &str); 4] = [
    (
        ZERO_CONTRACT,
        0,
        "WAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAADCKU",
    ),
    (
        PATTERN_CONTRACT,
        1,
        "WAAQQDYWDUSCWMRZIBDU4VK4MNVHC6D7Q2GZJG5CVGYLPPWFZTJ5UAAAAAAAAAAAAEDIG",
    ),
    (
        PATTERN_CONTRACT,
        0x0123_4567_89ab_cdef,
        "WAAQQDYWDUSCWMRZIBDU4VK4MNVHC6D7Q2GZJG5CVGYLPPWFZTJ5UAJDIVTYTK6N55ZDU",
    ),
    (
        PATTERN_CONTRACT,
        u64::MAX,
        "WAAQQDYWDUSCWMRZIBDU4VK4MNVHC6D7Q2GZJG5CVGYLPPWFZTJ5V7777777777777DDK",
    ),
];

#[test]
fn host_encodes_muxed_contracts_exactly_like_the_sdk() {
    let env = Env::default();
    for (contract, id, expected) in VECTORS {
        let address = Address::from_str(&env, contract);
        let muxed = MuxedAddress::new(address, id);
        assert_eq!(
            muxed.to_strkey(),
            String::from_str(&env, expected),
            "id {id}"
        );
    }
}

#[test]
fn host_decodes_w_strkeys_into_contract_and_routing_id() {
    let env = Env::default();
    for (contract, id, w) in VECTORS {
        let muxed = MuxedAddress::from_str(&env, w);
        assert_eq!(muxed.id(), Some(id));
        assert_eq!(muxed.address(), Address::from_str(&env, contract));
    }
}

#[test]
fn plain_contract_strkey_has_no_routing_id() {
    let env = Env::default();
    let plain = MuxedAddress::from_str(&env, PATTERN_CONTRACT);
    assert_eq!(plain.id(), None);
    assert_eq!(plain.to_strkey(), String::from_str(&env, PATTERN_CONTRACT));
}
