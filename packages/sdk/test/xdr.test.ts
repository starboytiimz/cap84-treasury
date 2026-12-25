import assert from "node:assert/strict";
import { describe, it } from "node:test";

import {
  base64ToBytes,
  bytesToBase64,
  bytesToHex,
  decodeContractEventBase64,
  decodeContractEventXdr,
  decodeScValBase64,
  decodeScValXdr,
  encodeContractEventBase64,
  encodeContractEventXdr,
  encodeScValBase64,
  encodeScValXdr,
  expectScAddress,
  expectScBool,
  expectScBytes,
  expectScI128,
  expectScString,
  expectScSymbol,
  expectScSymbolMap,
  expectScU32,
  expectScU64,
  hexToBytes,
  I64_MAX,
  I64_MIN,
  I128_MAX,
  I128_MIN,
  scAddress,
  scBool,
  scBytes,
  ScErrorType,
  scI32,
  scI64,
  scI128,
  scString,
  scSymbol,
  scSymbolMap,
  scU32,
  scU64,
  scU128,
  scVec,
  scVoid,
  U64_MAX,
  U128_MAX,
  XdrError,
  XdrWriter,
} from "../src/index.js";
import type { RawContractEvent, ScValNode } from "../src/index.js";

// Identical constants and hex vectors as `contracts/treasury/src/test/xdr_vectors.rs`.
const ZERO_CONTRACT = "CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAABSC4";
const PATTERN_CONTRACT = "CAAQQDYWDUSCWMRZIBDU4VK4MNVHC6D7Q2GZJG5CVGYLPPWFZTJ5U2RQ";
const PATTERN_ACCOUNT = "GAAQQDYWDUSCWMRZIBDU4VK4MNVHC6D7Q2GZJG5CVGYLPPWFZTJ5V6UJ";
const PATTERN_MUXED_ACCOUNT_42 =
  "MAAQQDYWDUSCWMRZIBDU4VK4MNVHC6D7Q2GZJG5CVGYLPPWFZTJ5UAAAAAAAAAAAFKYT6";
const PATTERN_W_HEX_ID =
  "WAAQQDYWDUSCWMRZIBDU4VK4MNVHC6D7Q2GZJG5CVGYLPPWFZTJ5UAJDIVTYTK6N55ZDU";

describe("portable hex & base64 codecs", () => {
  it("round-trips every byte length from 0..=65 and rejects malformed padding", () => {
    for (let len = 0; len <= 65; len++) {
      const sample = Uint8Array.from({ length: len }, (_, i) => (i * 53 + len) & 0xff);
      assert.deepEqual(hexToBytes(bytesToHex(sample)), sample);
      assert.deepEqual(base64ToBytes(bytesToBase64(sample)), sample);
    }
    assert.deepEqual(hexToBytes("CAFEBABE"), new Uint8Array([0xca, 0xfe, 0xba, 0xbe]));
    assert.throws(() => hexToBytes("abc"), XdrError);
    assert.throws(() => hexToBytes("zz"), XdrError);
    assert.throws(() => base64ToBytes("abc"), XdrError);
    assert.throws(() => base64ToBytes("ab$="), XdrError);
    // Non-canonical base64 trailing bits (`"AB=="` vs canonical `"AA=="` for `[0]`).
    assert.deepEqual(base64ToBytes("AA=="), new Uint8Array([0]));
    assert.throws(() => base64ToBytes("AB=="), /trailing bits/);
  });
});

describe("Protocol 30 ScAddress & CAP-0084 MuxedContract XDR wire vectors", () => {
  const ADDRESS_VECTORS: ReadonlyArray<
    readonly [string, string, "contract" | "account" | "muxedAccount" | "muxedContract", bigint | undefined, string]
  > = [
    [
      PATTERN_CONTRACT,
      "000000120000000101080f161d242b323940474e555c636a71787f868d949ba2a9b0b7bec5ccd3da",
      "contract",
      undefined,
      PATTERN_CONTRACT,
    ],
    [
      PATTERN_ACCOUNT,
      "00000012000000000000000001080f161d242b323940474e555c636a71787f868d949ba2a9b0b7bec5ccd3da",
      "account",
      undefined,
      PATTERN_ACCOUNT,
    ],
    [
      PATTERN_MUXED_ACCOUNT_42,
      "0000001200000002000000000000002a01080f161d242b323940474e555c636a71787f868d949ba2a9b0b7bec5ccd3da",
      "muxedAccount",
      42n,
      PATTERN_ACCOUNT,
    ],
    [
      PATTERN_W_HEX_ID,
      "00000012000000050123456789abcdef01080f161d242b323940474e555c636a71787f868d949ba2a9b0b7bec5ccd3da",
      "muxedContract",
      0x0123_4567_89ab_cdefn,
      PATTERN_CONTRACT,
    ],
  ];

  for (const [strkey, expectedHex, expectedKind, expectedMuxedId, expectedBase] of ADDRESS_VECTORS) {
    it(`matches soroban-sdk 30.0.0 XDR for ${expectedKind} (${strkey.slice(0, 8)}...)`, () => {
      const node = scAddress(strkey);
      assert.equal(bytesToHex(encodeScValXdr(node)), expectedHex);

      const decoded = expectScAddress(decodeScValXdr(hexToBytes(expectedHex)));
      assert.equal(decoded.address, strkey);
      assert.equal(decoded.addressKind, expectedKind);
      assert.equal(decoded.baseAddress, expectedBase);
      assert.equal(decoded.muxedId, expectedMuxedId);
    });
  }
});

describe("ScVal primitive, 128-bit integer, collection & ContractEvent XDR", () => {
  it("matches soroban-sdk 30.0.0 two's-complement i128 wire vectors across boundaries", () => {
    const vectors: ReadonlyArray<readonly [bigint, string]> = [
      [0n, "0000000a00000000000000000000000000000000"],
      [-1n, "0000000affffffffffffffffffffffffffffffff"],
      [I128_MIN, "0000000a80000000000000000000000000000000"],
      [I128_MAX, "0000000a7fffffffffffffffffffffffffffffff"],
    ];
    for (const [val, expectedHex] of vectors) {
      const encoded = encodeScValXdr(scI128(val));
      assert.equal(bytesToHex(encoded), expectedHex, String(val));
      assert.equal(expectScI128(decodeScValXdr(encoded)), val);
    }

    for (const sample of [-0x1_0000_0000_0000_0001n, -(1n << 64n), -42n, 42n, 1n << 96n]) {
      assert.equal(expectScI128(decodeScValBase64(encodeScValBase64(scI128(sample)))), sample);
    }

    assert.throws(() => scI128(I128_MIN - 1n), XdrError);
    assert.throws(() => scI128(I128_MAX + 1n), XdrError);
  });

  it("round-trips scalars, errors, bytes, strings, symbols, vectors and maps", () => {
    const composite = scVec([
      scVoid(),
      scBool(true),
      scBool(false),
      scU32(0xffff_ffff),
      scI32(-0x8000_0000),
      scU64(U64_MAX),
      scI64(I64_MIN),
      scI64(I64_MAX),
      scU128(U128_MAX),
      scBytes(new Uint8Array([1, 2, 3, 4, 5])),
      scString("Desk A / Invoice 2026-42"),
      scSymbol("attributed_with_ref"),
      { kind: "error", errorType: ScErrorType.Contract, errorCode: 34 },
      { kind: "timepoint", value: 1_798_192_000n },
      { kind: "duration", value: 86_400n },
      scSymbolMap({
        zeta: scU32(1),
        alpha: scBool(true),
        omitted: undefined,
      }),
    ]);

    const b64 = encodeScValBase64(composite);
    const decoded = decodeScValBase64(b64);
    assert.deepEqual(decoded, composite);
    if (decoded.kind === "vec") {
      assert.equal(expectScBool(decoded.items[1]), true);
      assert.equal(expectScU32(decoded.items[3]), 0xffff_ffff);
      assert.equal(expectScU64(decoded.items[5]), U64_MAX);
      assert.deepEqual(expectScBytes(decoded.items[9], 5), new Uint8Array([1, 2, 3, 4, 5]));
      assert.equal(expectScString(decoded.items[10]), "Desk A / Invoice 2026-42");
      assert.equal(expectScSymbol(decoded.items[11]), "attributed_with_ref");
      const symMap = expectScSymbolMap(decoded.items[15]);
      assert.deepEqual([...symMap.keys()], ["alpha", "zeta"]);
    }
  });

  it("matches soroban-sdk 30.0.0 Deposited ContractEvent XDR byte-for-byte", () => {
    const expectedHex =
      "00000000" +
      "00000001" +
      "01080f161d242b323940474e555c636a71787f868d949ba2a9b0b7bec5ccd3da" +
      "00000001" +
      "00000000" +
      "00000003" +
      "0000000f000000096465706f7369746564000000" +
      "00000005000000000000002a" +
      "00000012000000010000000000000000000000000000000000000000000000000000000000000000" +
      "000000110000000100000003" +
      "0000000f00000006616d6f756e740000" +
      "0000000a00000000000000000000000007735940" +
      "0000000f0000000762616c616e636500" +
      "0000000a0000000000000000000000001dcd6500" +
      "0000000f0000000466726f6d" +
      "00000012000000000000000001080f161d242b323940474e555c636a71787f868d949ba2a9b0b7bec5ccd3da";

    const event: RawContractEvent = {
      contractId: PATTERN_CONTRACT,
      eventType: "contract",
      topics: [scSymbol("deposited"), scU64(42n), scAddress(ZERO_CONTRACT)],
      data: scSymbolMap({
        from: scAddress(PATTERN_ACCOUNT),
        amount: scI128(125_000_000n),
        balance: scI128(500_000_000n),
      }),
    };

    assert.equal(bytesToHex(encodeContractEventXdr(event)), expectedHex);
    assert.deepEqual(decodeContractEventXdr(hexToBytes(expectedHex)), event);
    assert.deepEqual(decodeContractEventBase64(encodeContractEventBase64(event)), event);
  });

  it("rejects non-zero padding, trailing bytes, illegal symbols and truncated buffers", () => {
    // Non-zero XDR alignment padding after 1-byte opaque payload.
    const dirtyPad = hexToBytes("0000000d00000001aa010000");
    assert.throws(() => decodeScValXdr(dirtyPad), /padding/);

    // Trailing unconsumed bytes after a valid ScVal::Void.
    const trailing = hexToBytes("0000000100000000");
    assert.throws(() => decodeScValXdr(trailing), /unconsumed/);

    // Truncated ScVal::U64.
    assert.throws(() => decodeScValXdr(hexToBytes("000000050000")), /EOF/);

    // Illegal ScSymbol characters and >32 length.
    assert.throws(() => scSymbol("bad-dash"), XdrError);
    assert.throws(() => scSymbol("a".repeat(33)), XdrError);

    // Duplicate map keys rejected by expectScSymbolMap.
    const dupMap: ScValNode = {
      kind: "map",
      entries: [
        { key: scSymbol("a"), val: scU32(1) },
        { key: scSymbol("a"), val: scU32(2) },
      ],
    };
    assert.throws(() => expectScSymbolMap(dupMap), /duplicate symbol key/);

    // Unknown ScVal discriminant.
    const w = new XdrWriter();
    w.writeU32(999);
    assert.throws(() => decodeScValXdr(w.toBytes()), /unsupported ScValType/);
  });
});
