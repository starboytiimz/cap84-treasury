import assert from "node:assert/strict";
import { describe, it } from "node:test";

import {
  base32Encode,
  crc16xmodem,
  decodeStrkey,
  encodeAccount,
  encodeContract,
  encodeMuxedAccount,
  encodeMuxedContract,
  parseMuxedContract,
  routingIdOf,
  strkeyKind,
  StrkeyError,
  toMuxedContract,
  U64_MAX,
} from "../src/index.js";

// Same constants as contracts/treasury/src/test/strkey_vectors.rs, which pins
// them against the Soroban host's own strkey implementation.
const ZERO_CONTRACT = "CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAABSC4";
const PATTERN_CONTRACT = "CAAQQDYWDUSCWMRZIBDU4VK4MNVHC6D7Q2GZJG5CVGYLPPWFZTJ5U2RQ";
const HOST_VECTORS: ReadonlyArray<readonly [string, bigint, string]> = [
  [ZERO_CONTRACT, 0n, "WAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAADCKU"],
  [PATTERN_CONTRACT, 1n, "WAAQQDYWDUSCWMRZIBDU4VK4MNVHC6D7Q2GZJG5CVGYLPPWFZTJ5UAAAAAAAAAAAAEDIG"],
  [
    PATTERN_CONTRACT,
    0x0123_4567_89ab_cdefn,
    "WAAQQDYWDUSCWMRZIBDU4VK4MNVHC6D7Q2GZJG5CVGYLPPWFZTJ5UAJDIVTYTK6N55ZDU",
  ],
  [PATTERN_CONTRACT, U64_MAX, "WAAQQDYWDUSCWMRZIBDU4VK4MNVHC6D7Q2GZJG5CVGYLPPWFZTJ5V7777777777777DDK"],
];

const bytes32 = (seed: number): Uint8Array =>
  Uint8Array.from({ length: 32 }, (_, i) => (i * 7 + seed) & 0xff);

describe("W... encoding", () => {
  for (const [contract, id, expected] of HOST_VECTORS) {
    it(`matches the host vector for id ${id}`, () => {
      assert.equal(toMuxedContract(contract, id), expected);
      assert.deepEqual(parseMuxedContract(expected), { contract, id });
    });
  }

  it("produces 69-character strings starting with W", () => {
    for (let seed = 0; seed < 16; seed++) {
      const w = encodeMuxedContract(bytes32(seed), BigInt(seed) * 0x1_0000_0001n);
      assert.equal(w.length, 69);
      assert.ok(w.startsWith("W"));
    }
  });

  it("accepts numbers and bigints for the id and treats them identically", () => {
    assert.equal(toMuxedContract(PATTERN_CONTRACT, 99), toMuxedContract(PATTERN_CONTRACT, 99n));
  });

  it("round-trips ids at the u64 edges", () => {
    for (const id of [0n, 1n, 2n ** 32n - 1n, 2n ** 32n, 2n ** 63n, U64_MAX]) {
      assert.equal(parseMuxedContract(toMuxedContract(ZERO_CONTRACT, id)).id, id);
    }
  });

  it("rejects ids outside u64", () => {
    for (const id of [-1n, U64_MAX + 1n, 2n ** 80n]) {
      assert.throws(() => toMuxedContract(ZERO_CONTRACT, id), StrkeyError, String(id));
    }
  });

  it("only muxes contract addresses", () => {
    const g = encodeAccount(bytes32(3));
    assert.throws(() => toMuxedContract(g, 1n), /expected a C\.\.\. contract address/);
    const w = toMuxedContract(ZERO_CONTRACT, 1n);
    assert.throws(() => toMuxedContract(w, 2n), /expected a C\.\.\. contract address/);
  });

  it("parseMuxedContract refuses non-W inputs", () => {
    assert.throws(() => parseMuxedContract(ZERO_CONTRACT), /expected a W\.\.\./);
    assert.throws(
      () => parseMuxedContract(encodeMuxedAccount(bytes32(1), 5n)),
      /expected a W\.\.\./,
    );
  });
});

describe("decodeStrkey", () => {
  it("identifies every supported kind", () => {
    const key = bytes32(9);
    assert.equal(strkeyKind(encodeAccount(key)), "account");
    assert.equal(strkeyKind(encodeContract(key)), "contract");
    assert.equal(strkeyKind(encodeMuxedAccount(key, 12n)), "muxedAccount");
    assert.equal(strkeyKind(encodeMuxedContract(key, 12n)), "muxedContract");
    assert.equal(strkeyKind("not a strkey"), undefined);
  });

  it("prefixes G, C, M and W as the version bytes require", () => {
    const key = bytes32(5);
    assert.equal(encodeAccount(key)[0], "G");
    assert.equal(encodeContract(key)[0], "C");
    assert.equal(encodeMuxedAccount(key, 1n)[0], "M");
    assert.equal(encodeMuxedContract(key, 1n)[0], "W");
  });

  it("recovers the exact key bytes and id", () => {
    const key = bytes32(21);
    const decoded = decodeStrkey(encodeMuxedAccount(key, 424242n));
    assert.equal(decoded.kind, "muxedAccount");
    if (decoded.kind === "muxedAccount") {
      assert.deepEqual(decoded.key, key);
      assert.equal(decoded.id, 424242n);
    }
  });

  it("decodes the well-known zero account address", () => {
    assert.equal(
      encodeAccount(new Uint8Array(32)),
      "GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF",
    );
  });

  it("rejects any single-character corruption of a W address", () => {
    const w = toMuxedContract(PATTERN_CONTRACT, 31337n);
    const alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    for (let i = 0; i < w.length; i++) {
      const replacement = alphabet[(alphabet.indexOf(w[i]!) + 1) % alphabet.length]!;
      const corrupted = w.slice(0, i) + replacement + w.slice(i + 1);
      assert.throws(() => decodeStrkey(corrupted), StrkeyError, `position ${i}`);
    }
  });

  it("rejects wrong lengths, case changes and whitespace", () => {
    const w = toMuxedContract(PATTERN_CONTRACT, 1n);
    assert.throws(() => decodeStrkey(w.slice(0, -1)), StrkeyError);
    assert.throws(() => decodeStrkey(`${w}A`), StrkeyError);
    assert.throws(() => decodeStrkey(w.toLowerCase()), /upper-case/);
    assert.throws(() => decodeStrkey(` ${w}`), /whitespace/);
    assert.throws(() => decodeStrkey(""), StrkeyError);
  });

  it("rejects unsupported version bytes even with a valid checksum", () => {
    // A well-formed secret-seed strkey (S...): never an address.
    const body = new Uint8Array(33);
    body[0] = 18 << 3;
    const crc = crc16xmodem(body);
    const full = new Uint8Array([...body, crc & 0xff, crc >>> 8]);
    const seed = base32Encode(full);
    assert.ok(seed.startsWith("S"));
    assert.throws(() => decodeStrkey(seed), /unsupported strkey version/);
  });

  it("rejects a C address whose payload length is wrong", () => {
    assert.throws(() => encodeContract(new Uint8Array(31)), /32 bytes/);
    assert.throws(() => encodeMuxedContract(new Uint8Array(33), 1n), /32 bytes/);
  });
});

describe("routingIdOf", () => {
  it("returns the memo id of W... and M... addresses", () => {
    assert.equal(routingIdOf(toMuxedContract(ZERO_CONTRACT, 77n)), 77n);
    assert.equal(routingIdOf(encodeMuxedAccount(bytes32(2), 5n)), 5n);
  });

  it("returns undefined for plain G... and C... addresses", () => {
    assert.equal(routingIdOf(ZERO_CONTRACT), undefined);
    assert.equal(routingIdOf(encodeAccount(bytes32(2))), undefined);
  });
});
