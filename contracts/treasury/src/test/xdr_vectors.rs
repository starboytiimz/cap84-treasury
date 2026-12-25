//! Cross-language Protocol 30 CAP-0084 XDR wire vectors.
//!
//! `packages/sdk/test/xdr.test.ts` asserts the exact same hex strings against
//! `@cap84-treasury/sdk`, guaranteeing that `ScAddress::MuxedContract (5)`,
//! signed `i128` two's-complement splitting, and sparse `#[contractevent]`
//! `ContractEvent` serialization match `soroban-sdk 30.0.0` byte-for-byte.

use soroban_sdk::{
    xdr::{Limits, ScVal, WriteXdr},
    Address, BytesN, Env, Event, MuxedAddress, TryIntoVal,
};

use crate::events::{AttributedWithRef, Deposited, Withdrawn};

use super::strkey_vectors::{PATTERN_CONTRACT, ZERO_CONTRACT};

const PATTERN_ACCOUNT: &str = "GAAQQDYWDUSCWMRZIBDU4VK4MNVHC6D7Q2GZJG5CVGYLPPWFZTJ5V6UJ";
const PATTERN_MUXED_ACCOUNT_42: &str =
    "MAAQQDYWDUSCWMRZIBDU4VK4MNVHC6D7Q2GZJG5CVGYLPPWFZTJ5UAAAAAAAAAAAFKYT6";
const PATTERN_W_HEX_ID: &str =
    "WAAQQDYWDUSCWMRZIBDU4VK4MNVHC6D7Q2GZJG5CVGYLPPWFZTJ5UAJDIVTYTK6N55ZDU";

fn to_hex(bytes: &[u8]) -> std::string::String {
    let mut out = std::string::String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use core::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

#[test]
fn host_scaddress_xdr_matches_sdk_wire_vectors() {
    let env = Env::default();

    // 1. Plain `C...` contract address: ScVal::Address (18) + ScAddress::Contract (1) + 32 bytes.
    let c_addr = Address::from_str(&env, PATTERN_CONTRACT);
    let c_scval: ScVal = c_addr.to_val().try_into_val(&env).unwrap();
    assert_eq!(
        to_hex(&c_scval.to_xdr(Limits::none()).unwrap()),
        "000000120000000101080f161d242b323940474e555c636a71787f868d949ba2a9b0b7bec5ccd3da"
    );

    // 2. Plain `G...` account address: ScVal::Address (18) + ScAddress::Account (0) + Ed25519 (0) + 32 bytes.
    let g_addr = Address::from_str(&env, PATTERN_ACCOUNT);
    let g_scval: ScVal = g_addr.to_val().try_into_val(&env).unwrap();
    assert_eq!(
        to_hex(&g_scval.to_xdr(Limits::none()).unwrap()),
        "00000012000000000000000001080f161d242b323940474e555c636a71787f868d949ba2a9b0b7bec5ccd3da"
    );

    // 3. SEP-23 `M...` muxed account: ScVal::Address (18) + ScAddress::MuxedAccount (2) + id(42) + 32 bytes.
    let m_addr = MuxedAddress::from_str(&env, PATTERN_MUXED_ACCOUNT_42);
    let m_scval: ScVal = m_addr.to_val().try_into_val(&env).unwrap();
    assert_eq!(
        to_hex(&m_scval.to_xdr(Limits::none()).unwrap()),
        "0000001200000002000000000000002a01080f161d242b323940474e555c636a71787f868d949ba2a9b0b7bec5ccd3da"
    );

    // 4. CAP-0084 `W...` muxed contract: ScVal::Address (18) + ScAddress::MuxedContract (5) + id + 32-byte contract_id.
    let w_addr = MuxedAddress::from_str(&env, PATTERN_W_HEX_ID);
    let w_scval: ScVal = w_addr.to_val().try_into_val(&env).unwrap();
    assert_eq!(
        to_hex(&w_scval.to_xdr(Limits::none()).unwrap()),
        "00000012000000050123456789abcdef01080f161d242b323940474e555c636a71787f868d949ba2a9b0b7bec5ccd3da"
    );
}

#[test]
fn host_i128_and_contract_event_xdr_match_sdk_wire_vectors() {
    use soroban_sdk::TryIntoVal as _;
    let env = Env::default();

    for (num, expected_hex) in [
        (0_i128, "0000000a00000000000000000000000000000000"),
        (-1_i128, "0000000affffffffffffffffffffffffffffffff"),
        (i128::MIN, "0000000a80000000000000000000000000000000"),
        (i128::MAX, "0000000a7fffffffffffffffffffffffffffffff"),
    ] {
        let v: soroban_sdk::Val = soroban_sdk::IntoVal::into_val(&num, &env);
        let sc: ScVal = v.try_into_val(&env).unwrap();
        assert_eq!(to_hex(&sc.to_xdr(Limits::none()).unwrap()), expected_hex);
    }

    let treasury = Address::from_str(&env, PATTERN_CONTRACT);
    let token = Address::from_str(&env, ZERO_CONTRACT);
    let payer = Address::from_str(&env, PATTERN_ACCOUNT);

    // Pinned `Deposited` ContractEvent XDR.
    let dep = Deposited {
        account_id: 42,
        token: token.clone(),
        from: payer.clone(),
        amount: 125_000_000,
        balance: 500_000_000,
    }
    .to_xdr(&env, &treasury);
    let dep_bytes = dep.to_xdr(Limits::none()).unwrap();
    assert_eq!(
        to_hex(&dep_bytes),
        std::concat!(
            "00000000", // ext = V0
            "00000001", // contract_id = Some
            "01080f161d242b323940474e555c636a71787f868d949ba2a9b0b7bec5ccd3da",
            "00000001", // ContractEventType::Contract
            "00000000", // ContractEventBody::V0
            "00000003", // 3 topics: Symbol("deposited"), U64(42), Address(ZERO_CONTRACT)
            "0000000f000000096465706f7369746564000000",
            "00000005000000000000002a",
            "00000012000000010000000000000000000000000000000000000000000000000000000000000000",
            "000000110000000100000003", // ScVal::Map(Some(3 entries)) sorted: amount, balance, from
            "0000000f00000006616d6f756e740000",
            "0000000a00000000000000000000000007735940",
            "0000000f0000000762616c616e636500",
            "0000000a0000000000000000000000001dcd6500",
            "0000000f0000000466726f6d",
            "00000012000000000000000001080f161d242b323940474e555c636a71787f868d949ba2a9b0b7bec5ccd3da",
        )
    );

    // Pinned sparse `Withdrawn` ContractEvent XDR when `to_muxed_id == None`
    // (proving `to_muxed_id` is omitted from the sparse ScMap).
    let w_none = Withdrawn {
        account_id: 7,
        token: token.clone(),
        to: payer,
        to_muxed_id: None,
        amount: 50,
        balance: 0,
    }
    .to_xdr(&env, &treasury);
    let w_none_hex = to_hex(&w_none.to_xdr(Limits::none()).unwrap());
    // Map has 3 entries (`amount`, `balance`, `to`), omitting `to_muxed_id`.
    assert!(w_none_hex.contains("000000110000000100000003"));

    // Pinned `AttributedWithRef` ContractEvent XDR with 4 topics.
    let ext_ref = BytesN::from_array(&env, &[0xabu8; 32]);
    let attr = AttributedWithRef {
        external_ref: ext_ref,
        account_id: 9,
        token,
        amount: 777,
        balance: 1_777,
    }
    .to_xdr(&env, &treasury);
    let attr_hex = to_hex(&attr.to_xdr(Limits::none()).unwrap());
    assert!(attr_hex.contains("000000040000000f00000013617474726962757465645f776974685f72656600"));
}
