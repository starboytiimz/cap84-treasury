import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { base32Decode, base32Encode, crc16xmodem } from "../src/index.js";

const ascii = (text: string): Uint8Array => new TextEncoder().encode(text);

describe("base32", () => {
  // RFC 4648 section 10, with padding stripped.
  const rfc: ReadonlyArray<readonly [string, string]> = [
    ["", ""],
    ["f", "MY"],
    ["fo", "MZXQ"],
    ["foo", "MZXW6"],
    ["foob", "MZXW6YQ"],
    ["fooba", "MZXW6YTB"],
    ["foobar", "MZXW6YTBOI"],
  ];

  for (const [plain, encoded] of rfc) {
    it(`round-trips RFC 4648 vector ${JSON.stringify(plain)}`, () => {
      assert.equal(base32Encode(ascii(plain)), encoded);
      assert.deepEqual(base32Decode(encoded), ascii(plain));
    });
  }

  it("round-trips every length up to 64 bytes", () => {
    for (let length = 0; length <= 64; length++) {
      const bytes = Uint8Array.from({ length }, (_, i) => (i * 37 + length) & 0xff);
      assert.deepEqual(base32Decode(base32Encode(bytes)), bytes, `length ${length}`);
    }
  });

  it("rejects characters outside the alphabet", () => {
    for (const bad of ["MZXW1", "mzxw6", "MZXW6=", "MZ XW"]) {
      assert.throws(() => base32Decode(bad), RangeError, bad);
    }
  });

  it("rejects lengths that cannot come from whole bytes", () => {
    for (const bad of ["M", "MZX", "MZXW6Y"]) {
      assert.throws(() => base32Decode(bad), /length/, bad);
    }
  });

  it("rejects non-canonical trailing bits", () => {
    // "MZ" is canonical for "f"; "MY" -> "MZ" differs only in padding bits.
    assert.deepEqual(base32Decode("MY"), ascii("f"));
    assert.throws(() => base32Decode("MZ"), /trailing bits/);
  });
});

describe("crc16xmodem", () => {
  it("matches the catalogue check value for '123456789'", () => {
    assert.equal(crc16xmodem(ascii("123456789")), 0x31c3);
  });

  it("is zero for empty input and changes on a single flipped bit", () => {
    assert.equal(crc16xmodem(new Uint8Array()), 0);
    const data = ascii("cap84");
    const flipped = Uint8Array.from(data);
    flipped[2] = flipped[2]! ^ 1;
    assert.notEqual(crc16xmodem(data), crc16xmodem(flipped));
  });
});
