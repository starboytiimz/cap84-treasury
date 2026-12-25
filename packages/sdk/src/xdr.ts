/**
 * Protocol 30 RFC 4506 XDR & Soroban `ScVal` / `ContractEvent` wire codec with
 * native CAP-0084 `ScAddress::MuxedContract` (`W...`, discriminant 5) support.
 *
 * Portable across Node.js and browser runtimes (zero `Buffer` or external SDK
 * dependency) and pinned byte-for-byte against `soroban-sdk 30.0.0` in
 * `contracts/treasury/src/test/xdr_vectors.rs`.
 */

import {
  assertU64,
  decodeStrkey,
  encodeAccount,
  encodeContract,
  encodeMuxedAccount,
  encodeMuxedContract,
  U64_MAX,
} from "./strkey.js";
import type { StrkeyKind } from "./strkey.js";

export const MAX_XDR_DEPTH = 64;
export const SCSYMBOL_LIMIT = 32;

export const I128_MIN = -(1n << 127n);
export const I128_MAX = (1n << 127n) - 1n;
export const U128_MAX = (1n << 128n) - 1n;
export const I64_MIN = -(1n << 63n);
export const I64_MAX = (1n << 63n) - 1n;

const U64_MOD = 1n << 64n;
const U64_MASK = U64_MAX;

export const ScValType = {
  Bool: 0,
  Void: 1,
  Error: 2,
  U32: 3,
  I32: 4,
  U64: 5,
  I64: 6,
  Timepoint: 7,
  Duration: 8,
  U128: 9,
  I128: 10,
  Bytes: 13,
  String: 14,
  Symbol: 15,
  Vec: 16,
  Map: 17,
  Address: 18,
} as const;

export const ScAddressType = {
  Account: 0,
  Contract: 1,
  MuxedAccount: 2,
  ClaimableBalance: 3,
  LiquidityPool: 4,
  MuxedContract: 5,
} as const;

export const ScErrorType = {
  Contract: 0,
  WasmVm: 1,
  Context: 2,
  Storage: 3,
  Object: 4,
  Crypto: 5,
  Events: 6,
  Budget: 7,
  Value: 8,
  Auth: 9,
} as const;

export const ContractEventTypeCode = {
  System: 0,
  Contract: 1,
  Diagnostic: 2,
} as const;

export type ContractEventKind = "system" | "contract" | "diagnostic";

export interface ScMapEntryNode {
  readonly key: ScValNode;
  readonly val: ScValNode;
}

export type ScValNode =
  | { readonly kind: "bool"; readonly value: boolean }
  | { readonly kind: "void" }
  | { readonly kind: "error"; readonly errorType: number; readonly errorCode: number }
  | { readonly kind: "u32"; readonly value: number }
  | { readonly kind: "i32"; readonly value: number }
  | { readonly kind: "u64"; readonly value: bigint }
  | { readonly kind: "i64"; readonly value: bigint }
  | { readonly kind: "timepoint"; readonly value: bigint }
  | { readonly kind: "duration"; readonly value: bigint }
  | { readonly kind: "u128"; readonly value: bigint }
  | { readonly kind: "i128"; readonly value: bigint }
  | { readonly kind: "bytes"; readonly value: Uint8Array }
  | { readonly kind: "string"; readonly value: string }
  | { readonly kind: "symbol"; readonly value: string }
  | { readonly kind: "vec"; readonly items: readonly ScValNode[] }
  | { readonly kind: "map"; readonly entries: readonly ScMapEntryNode[] }
  | {
      readonly kind: "address";
      readonly address: string;
      readonly addressKind: StrkeyKind;
      readonly baseAddress: string;
      readonly muxedId?: bigint;
    };

export interface RawContractEvent {
  readonly contractId?: string;
  readonly eventType: ContractEventKind;
  readonly topics: readonly ScValNode[];
  readonly data: ScValNode;
}

export class XdrError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "XdrError";
  }
}

// -------------------------------------------------- portable hex & base64

const HEX_DIGITS = "0123456789abcdef";

export function bytesToHex(bytes: Uint8Array): string {
  let out = "";
  for (let i = 0; i < bytes.length; i++) {
    const b = bytes[i]!;
    out += HEX_DIGITS[b >>> 4]! + HEX_DIGITS[b & 0x0f]!;
  }
  return out;
}

export function hexToBytes(hex: string): Uint8Array {
  if (hex.length % 2 !== 0) {
    throw new XdrError(`hex string length must be even, got ${hex.length}`);
  }
  const out = new Uint8Array(hex.length / 2);
  for (let i = 0; i < out.length; i++) {
    const hi = parseHexNibble(hex.charCodeAt(i * 2), i * 2);
    const lo = parseHexNibble(hex.charCodeAt(i * 2 + 1), i * 2 + 1);
    out[i] = (hi << 4) | lo;
  }
  return out;
}

function parseHexNibble(code: number, pos: number): number {
  if (code >= 0x30 && code <= 0x39) return code - 0x30;
  if (code >= 0x61 && code <= 0x66) return code - 0x61 + 10;
  if (code >= 0x41 && code <= 0x46) return code - 0x41 + 10;
  throw new XdrError(`invalid hex character at index ${pos}`);
}

const B64_ALPHABET = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const B64_LOOKUP = (() => {
  const table = new Int16Array(128).fill(-1);
  for (let i = 0; i < B64_ALPHABET.length; i++) {
    table[B64_ALPHABET.charCodeAt(i)] = i;
  }
  return table;
})();

export function bytesToBase64(bytes: Uint8Array): string {
  let out = "";
  let i = 0;
  while (i + 2 < bytes.length) {
    const n = (bytes[i]! << 16) | (bytes[i + 1]! << 8) | bytes[i + 2]!;
    out +=
      B64_ALPHABET[(n >>> 18) & 63]! +
      B64_ALPHABET[(n >>> 12) & 63]! +
      B64_ALPHABET[(n >>> 6) & 63]! +
      B64_ALPHABET[n & 63]!;
    i += 3;
  }
  const rem = bytes.length - i;
  if (rem === 1) {
    const n = bytes[i]! << 16;
    out += B64_ALPHABET[(n >>> 18) & 63]! + B64_ALPHABET[(n >>> 12) & 63]! + "==";
  } else if (rem === 2) {
    const n = (bytes[i]! << 16) | (bytes[i + 1]! << 8);
    out +=
      B64_ALPHABET[(n >>> 18) & 63]! +
      B64_ALPHABET[(n >>> 12) & 63]! +
      B64_ALPHABET[(n >>> 6) & 63]! +
      "=";
  }
  return out;
}

export function base64ToBytes(text: string): Uint8Array {
  if (text.length === 0) return new Uint8Array(0);
  if (text.length % 4 !== 0) {
    throw new XdrError(`base64 length must be a multiple of 4, got ${text.length}`);
  }
  let pad = 0;
  if (text.endsWith("==")) pad = 2;
  else if (text.endsWith("=")) pad = 1;

  const outLen = (text.length / 4) * 3 - pad;
  const out = new Uint8Array(outLen);
  let outOffset = 0;

  for (let i = 0; i < text.length; i += 4) {
    const isLast = i + 4 === text.length;
    const c0 = decodeB64Char(text, i);
    const c1 = decodeB64Char(text, i + 1);
    const c2 = isLast && pad === 2 ? 0 : decodeB64Char(text, i + 2);
    const c3 = isLast && pad >= 1 ? 0 : decodeB64Char(text, i + 3);

    if (isLast && pad === 2 && (c1 & 0x0f) !== 0) {
      throw new XdrError("non-canonical base64 trailing bits");
    }
    if (isLast && pad === 1 && (c2 & 0x03) !== 0) {
      throw new XdrError("non-canonical base64 trailing bits");
    }

    const triple = (c0 << 18) | (c1 << 12) | (c2 << 6) | c3;
    out[outOffset++] = (triple >>> 16) & 0xff;
    if (outOffset < outLen) out[outOffset++] = (triple >>> 8) & 0xff;
    if (outOffset < outLen) out[outOffset++] = triple & 0xff;
  }
  return out;
}

function decodeB64Char(text: string, index: number): number {
  const code = text.charCodeAt(index);
  const val = code < 128 ? B64_LOOKUP[code]! : -1;
  if (val < 0) {
    throw new XdrError(`invalid base64 character at index ${index}`);
  }
  return val;
}

// -------------------------------------------------- XDR reader & writer

export class XdrWriter {
  private buf: Uint8Array;
  private view: DataView;
  private offset = 0;

  constructor(initialCapacity = 128) {
    const cap = Math.max(16, initialCapacity);
    this.buf = new Uint8Array(cap);
    this.view = new DataView(this.buf.buffer);
  }

  private ensure(extra: number): void {
    const needed = this.offset + extra;
    if (needed <= this.buf.length) return;
    let nextCap = this.buf.length * 2;
    while (nextCap < needed) nextCap *= 2;
    const grown = new Uint8Array(nextCap);
    grown.set(this.buf.subarray(0, this.offset));
    this.buf = grown;
    this.view = new DataView(this.buf.buffer);
  }

  writeU32(value: number): void {
    if (!Number.isInteger(value) || value < 0 || value > 0xffff_ffff) {
      throw new XdrError(`u32 out of range: ${value}`);
    }
    this.ensure(4);
    this.view.setUint32(this.offset, value, false);
    this.offset += 4;
  }

  writeI32(value: number): void {
    if (!Number.isInteger(value) || value < -0x8000_0000 || value > 0x7fff_ffff) {
      throw new XdrError(`i32 out of range: ${value}`);
    }
    this.ensure(4);
    this.view.setInt32(this.offset, value, false);
    this.offset += 4;
  }

  writeU64(value: bigint): void {
    if (typeof value !== "bigint" || value < 0n || value > U64_MAX) {
      throw new XdrError(`u64 out of range: ${String(value)}`);
    }
    this.ensure(8);
    this.view.setBigUint64(this.offset, value, false);
    this.offset += 8;
  }

  writeI64(value: bigint): void {
    if (typeof value !== "bigint" || value < I64_MIN || value > I64_MAX) {
      throw new XdrError(`i64 out of range: ${String(value)}`);
    }
    this.ensure(8);
    this.view.setBigInt64(this.offset, value, false);
    this.offset += 8;
  }

  writeBool(value: boolean): void {
    this.writeU32(value ? 1 : 0);
  }

  writeFixedOpaque(bytes: Uint8Array): void {
    const pad = (4 - (bytes.length % 4)) % 4;
    this.ensure(bytes.length + pad);
    this.buf.set(bytes, this.offset);
    this.offset += bytes.length;
    for (let i = 0; i < pad; i++) {
      this.buf[this.offset++] = 0;
    }
  }

  writeVarOpaque(bytes: Uint8Array): void {
    this.writeU32(bytes.length);
    this.writeFixedOpaque(bytes);
  }

  writeString(value: string): void {
    const utf8 = new TextEncoder().encode(value);
    this.writeVarOpaque(utf8);
  }

  toBytes(): Uint8Array {
    return this.buf.slice(0, this.offset);
  }
}

export class XdrReader {
  private readonly view: DataView;
  private offset = 0;

  constructor(private readonly bytes: Uint8Array) {
    this.view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  }

  get remaining(): number {
    return this.bytes.length - this.offset;
  }

  private requireBytes(count: number): void {
    if (this.offset + count > this.bytes.length) {
      throw new XdrError(
        `unexpected EOF reading ${count} bytes at offset ${this.offset} (total ${this.bytes.length})`,
      );
    }
  }

  readU32(): number {
    this.requireBytes(4);
    const val = this.view.getUint32(this.offset, false);
    this.offset += 4;
    return val;
  }

  readI32(): number {
    this.requireBytes(4);
    const val = this.view.getInt32(this.offset, false);
    this.offset += 4;
    return val;
  }

  readU64(): bigint {
    this.requireBytes(8);
    const val = this.view.getBigUint64(this.offset, false);
    this.offset += 8;
    return val;
  }

  readI64(): bigint {
    this.requireBytes(8);
    const val = this.view.getBigInt64(this.offset, false);
    this.offset += 8;
    return val;
  }

  readBool(): boolean {
    const raw = this.readU32();
    if (raw === 0) return false;
    if (raw === 1) return true;
    throw new XdrError(`invalid XDR boolean discriminant: ${raw}`);
  }

  readFixedOpaque(length: number): Uint8Array {
    if (length < 0) throw new XdrError(`negative opaque length: ${length}`);
    const pad = (4 - (length % 4)) % 4;
    this.requireBytes(length + pad);
    const slice = this.bytes.slice(this.offset, this.offset + length);
    this.offset += length;
    for (let i = 0; i < pad; i++) {
      if (this.bytes[this.offset++] !== 0) {
        throw new XdrError("non-zero XDR alignment padding byte");
      }
    }
    return slice;
  }

  readVarOpaque(maxLength = 256 * 1024): Uint8Array {
    const len = this.readU32();
    if (len > maxLength) {
      throw new XdrError(`XDR variable opaque length ${len} exceeds limit ${maxLength}`);
    }
    return this.readFixedOpaque(len);
  }

  readString(maxBytes = 256 * 1024): string {
    const raw = this.readVarOpaque(maxBytes);
    try {
      return new TextDecoder("utf-8", { fatal: true }).decode(raw);
    } catch {
      throw new XdrError("invalid UTF-8 sequence in XDR string");
    }
  }

  assertFullyConsumed(): void {
    if (this.offset !== this.bytes.length) {
      throw new XdrError(
        `trailing ${this.bytes.length - this.offset} unconsumed bytes in XDR buffer`,
      );
    }
  }
}

// -------------------------------------------------- ScVal constructors

export function validateScSymbol(symbol: string): void {
  if (symbol.length > SCSYMBOL_LIMIT) {
    throw new XdrError(`ScSymbol "${symbol}" exceeds ${SCSYMBOL_LIMIT} characters`);
  }
  for (let i = 0; i < symbol.length; i++) {
    const c = symbol.charCodeAt(i);
    const ok =
      (c >= 0x30 && c <= 0x39) ||
      (c >= 0x41 && c <= 0x5a) ||
      (c >= 0x61 && c <= 0x7a) ||
      c === 0x5f;
    if (!ok) {
      throw new XdrError(`ScSymbol "${symbol}" contains illegal character at index ${i}`);
    }
  }
}

export const scVoid = (): ScValNode => ({ kind: "void" });
export const scBool = (value: boolean): ScValNode => ({ kind: "bool", value });

export function scU32(value: number): ScValNode {
  if (!Number.isInteger(value) || value < 0 || value > 0xffff_ffff) {
    throw new XdrError(`u32 out of range: ${value}`);
  }
  return { kind: "u32", value };
}

export function scI32(value: number): ScValNode {
  if (!Number.isInteger(value) || value < -0x8000_0000 || value > 0x7fff_ffff) {
    throw new XdrError(`i32 out of range: ${value}`);
  }
  return { kind: "i32", value };
}

export function scU64(value: bigint | number): ScValNode {
  const big = typeof value === "number" ? BigInt(value) : value;
  assertU64(big);
  return { kind: "u64", value: big };
}

export function scI64(value: bigint | number): ScValNode {
  const big = typeof value === "number" ? BigInt(value) : value;
  if (big < I64_MIN || big > I64_MAX) {
    throw new XdrError(`i64 out of range: ${String(big)}`);
  }
  return { kind: "i64", value: big };
}

export function scU128(value: bigint | number): ScValNode {
  const big = typeof value === "number" ? BigInt(value) : value;
  if (big < 0n || big > U128_MAX) {
    throw new XdrError(`u128 out of range: ${String(big)}`);
  }
  return { kind: "u128", value: big };
}

export function scI128(value: bigint | number): ScValNode {
  const big = typeof value === "number" ? BigInt(value) : value;
  if (big < I128_MIN || big > I128_MAX) {
    throw new XdrError(`i128 out of range: ${String(big)}`);
  }
  return { kind: "i128", value: big };
}

export const scBytes = (value: Uint8Array): ScValNode => ({
  kind: "bytes",
  value: Uint8Array.from(value),
});

export const scString = (value: string): ScValNode => ({ kind: "string", value });

export function scSymbol(value: string): ScValNode {
  validateScSymbol(value);
  return { kind: "symbol", value };
}

export const scVec = (items: readonly ScValNode[]): ScValNode => ({
  kind: "vec",
  items: [...items],
});

export const scMap = (entries: readonly ScMapEntryNode[]): ScValNode => ({
  kind: "map",
  entries: [...entries],
});

/**
 * Builds a canonical Soroban symbol-keyed `ScVal::Map` sorted lexicographically
 * by key name, matching `soroban-sdk-macros` `#[contractevent]` map ordering.
 * Keys mapped to `undefined` are omitted (matching `sparse = true` default).
 */
export function scSymbolMap(fields: Readonly<Record<string, ScValNode | undefined>>): ScValNode {
  const keys = Object.keys(fields)
    .filter((k) => fields[k] !== undefined)
    .sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
  return {
    kind: "map",
    entries: keys.map((k) => ({ key: scSymbol(k), val: fields[k]! })),
  };
}

/**
 * Parses any supported Stellar strkey (`G...`, `C...`, `M...`, or CAP-0084 `W...`)
 * into a canonical `ScVal::Address` node.
 */
export function scAddress(strkey: string): ScValNode {
  const decoded = decodeStrkey(strkey);
  switch (decoded.kind) {
    case "account": {
      const canonical = encodeAccount(decoded.key);
      return {
        kind: "address",
        address: canonical,
        addressKind: "account",
        baseAddress: canonical,
      };
    }
    case "contract": {
      const canonical = encodeContract(decoded.contractId);
      return {
        kind: "address",
        address: canonical,
        addressKind: "contract",
        baseAddress: canonical,
      };
    }
    case "muxedAccount":
      return {
        kind: "address",
        address: encodeMuxedAccount(decoded.key, decoded.id),
        addressKind: "muxedAccount",
        baseAddress: encodeAccount(decoded.key),
        muxedId: decoded.id,
      };
    case "muxedContract":
      return {
        kind: "address",
        address: encodeMuxedContract(decoded.contractId, decoded.id),
        addressKind: "muxedContract",
        baseAddress: encodeContract(decoded.contractId),
        muxedId: decoded.id,
      };
  }
}

// -------------------------------------------------- ScVal encode / decode

function splitI128(value: bigint): { hi: bigint; lo: bigint } {
  if (value < I128_MIN || value > I128_MAX) {
    throw new XdrError(`i128 out of range: ${String(value)}`);
  }
  const unsigned = value < 0n ? (1n << 128n) + value : value;
  const hiUnsigned = unsigned >> 64n;
  const lo = unsigned & U64_MASK;
  const hi = hiUnsigned >= 1n << 63n ? hiUnsigned - U64_MOD : hiUnsigned;
  return { hi, lo };
}

function joinI128(hi: bigint, lo: bigint): bigint {
  return (hi << 64n) | lo;
}

export function writeScAddress(writer: XdrWriter, strkey: string): void {
  const decoded = decodeStrkey(strkey);
  switch (decoded.kind) {
    case "account":
      writer.writeU32(ScAddressType.Account);
      writer.writeU32(0); // PublicKeyType::PublicKeyTypeEd25519
      writer.writeFixedOpaque(decoded.key);
      return;
    case "contract":
      writer.writeU32(ScAddressType.Contract);
      writer.writeFixedOpaque(decoded.contractId);
      return;
    case "muxedAccount":
      writer.writeU32(ScAddressType.MuxedAccount);
      writer.writeU64(decoded.id);
      writer.writeFixedOpaque(decoded.key);
      return;
    case "muxedContract":
      writer.writeU32(ScAddressType.MuxedContract);
      writer.writeU64(decoded.id);
      writer.writeFixedOpaque(decoded.contractId);
      return;
  }
}

export function readScAddress(reader: XdrReader): Extract<ScValNode, { kind: "address" }> {
  const discriminant = reader.readU32();
  switch (discriminant) {
    case ScAddressType.Account: {
      const pkType = reader.readU32();
      if (pkType !== 0) {
        throw new XdrError(`unsupported PublicKeyType ${pkType} in ScAddress::Account`);
      }
      const key = reader.readFixedOpaque(32);
      const addr = encodeAccount(key);
      return { kind: "address", address: addr, addressKind: "account", baseAddress: addr };
    }
    case ScAddressType.Contract: {
      const contractId = reader.readFixedOpaque(32);
      const addr = encodeContract(contractId);
      return { kind: "address", address: addr, addressKind: "contract", baseAddress: addr };
    }
    case ScAddressType.MuxedAccount: {
      const id = reader.readU64();
      const key = reader.readFixedOpaque(32);
      return {
        kind: "address",
        address: encodeMuxedAccount(key, id),
        addressKind: "muxedAccount",
        baseAddress: encodeAccount(key),
        muxedId: id,
      };
    }
    case ScAddressType.MuxedContract: {
      const id = reader.readU64();
      const contractId = reader.readFixedOpaque(32);
      return {
        kind: "address",
        address: encodeMuxedContract(contractId, id),
        addressKind: "muxedContract",
        baseAddress: encodeContract(contractId),
        muxedId: id,
      };
    }
    default:
      throw new XdrError(`unsupported ScAddressType discriminant: ${discriminant}`);
  }
}

export function writeScVal(writer: XdrWriter, node: ScValNode, depth = 0): void {
  if (depth > MAX_XDR_DEPTH) {
    throw new XdrError(`XDR nesting depth exceeds ${MAX_XDR_DEPTH}`);
  }
  switch (node.kind) {
    case "bool":
      writer.writeU32(ScValType.Bool);
      writer.writeBool(node.value);
      return;
    case "void":
      writer.writeU32(ScValType.Void);
      return;
    case "error":
      if (node.errorType < 0 || node.errorType > 9 || !Number.isInteger(node.errorType)) {
        throw new XdrError(`unsupported ScErrorType: ${node.errorType}`);
      }
      writer.writeU32(ScValType.Error);
      writer.writeU32(node.errorType);
      writer.writeU32(node.errorCode);
      return;
    case "u32":
      writer.writeU32(ScValType.U32);
      writer.writeU32(node.value);
      return;
    case "i32":
      writer.writeU32(ScValType.I32);
      writer.writeI32(node.value);
      return;
    case "u64":
      writer.writeU32(ScValType.U64);
      writer.writeU64(node.value);
      return;
    case "i64":
      writer.writeU32(ScValType.I64);
      writer.writeI64(node.value);
      return;
    case "timepoint":
      writer.writeU32(ScValType.Timepoint);
      writer.writeU64(node.value);
      return;
    case "duration":
      writer.writeU32(ScValType.Duration);
      writer.writeU64(node.value);
      return;
    case "u128":
      if (node.value < 0n || node.value > U128_MAX) {
        throw new XdrError(`u128 out of range: ${String(node.value)}`);
      }
      writer.writeU32(ScValType.U128);
      writer.writeU64(node.value >> 64n);
      writer.writeU64(node.value & U64_MASK);
      return;
    case "i128": {
      const { hi, lo } = splitI128(node.value);
      writer.writeU32(ScValType.I128);
      writer.writeI64(hi);
      writer.writeU64(lo);
      return;
    }
    case "bytes":
      writer.writeU32(ScValType.Bytes);
      writer.writeVarOpaque(node.value);
      return;
    case "string":
      writer.writeU32(ScValType.String);
      writer.writeString(node.value);
      return;
    case "symbol":
      validateScSymbol(node.value);
      writer.writeU32(ScValType.Symbol);
      writer.writeString(node.value);
      return;
    case "vec":
      writer.writeU32(ScValType.Vec);
      writer.writeU32(1); // Option<ScVec>::Some
      writer.writeU32(node.items.length);
      for (const item of node.items) {
        writeScVal(writer, item, depth + 1);
      }
      return;
    case "map":
      writer.writeU32(ScValType.Map);
      writer.writeU32(1); // Option<ScMap>::Some
      writer.writeU32(node.entries.length);
      for (const entry of node.entries) {
        writeScVal(writer, entry.key, depth + 1);
        writeScVal(writer, entry.val, depth + 1);
      }
      return;
    case "address":
      writer.writeU32(ScValType.Address);
      writeScAddress(writer, node.address);
      return;
  }
}

export function readScVal(reader: XdrReader, depth = 0): ScValNode {
  if (depth > MAX_XDR_DEPTH) {
    throw new XdrError(`XDR nesting depth exceeds ${MAX_XDR_DEPTH}`);
  }
  const tag = reader.readU32();
  switch (tag) {
    case ScValType.Bool:
      return { kind: "bool", value: reader.readBool() };
    case ScValType.Void:
      return { kind: "void" };
    case ScValType.Error: {
      const errorType = reader.readU32();
      if (errorType > 9) {
        throw new XdrError(`unsupported ScErrorType: ${errorType}`);
      }
      const errorCode = reader.readU32();
      return { kind: "error", errorType, errorCode };
    }
    case ScValType.U32:
      return { kind: "u32", value: reader.readU32() };
    case ScValType.I32:
      return { kind: "i32", value: reader.readI32() };
    case ScValType.U64:
      return { kind: "u64", value: reader.readU64() };
    case ScValType.I64:
      return { kind: "i64", value: reader.readI64() };
    case ScValType.Timepoint:
      return { kind: "timepoint", value: reader.readU64() };
    case ScValType.Duration:
      return { kind: "duration", value: reader.readU64() };
    case ScValType.U128: {
      const hi = reader.readU64();
      const lo = reader.readU64();
      return { kind: "u128", value: (hi << 64n) | lo };
    }
    case ScValType.I128: {
      const hi = reader.readI64();
      const lo = reader.readU64();
      return { kind: "i128", value: joinI128(hi, lo) };
    }
    case ScValType.Bytes:
      return { kind: "bytes", value: reader.readVarOpaque() };
    case ScValType.String:
      return { kind: "string", value: reader.readString() };
    case ScValType.Symbol: {
      const sym = reader.readString(SCSYMBOL_LIMIT);
      validateScSymbol(sym);
      return { kind: "symbol", value: sym };
    }
    case ScValType.Vec: {
      const present = reader.readBool();
      if (!present) return { kind: "vec", items: [] };
      const len = reader.readU32();
      if (len > 4096) throw new XdrError(`ScVec length ${len} exceeds safety limit`);
      const items: ScValNode[] = [];
      for (let i = 0; i < len; i++) {
        items.push(readScVal(reader, depth + 1));
      }
      return { kind: "vec", items };
    }
    case ScValType.Map: {
      const present = reader.readBool();
      if (!present) return { kind: "map", entries: [] };
      const len = reader.readU32();
      if (len > 4096) throw new XdrError(`ScMap length ${len} exceeds safety limit`);
      const entries: ScMapEntryNode[] = [];
      for (let i = 0; i < len; i++) {
        const key = readScVal(reader, depth + 1);
        const val = readScVal(reader, depth + 1);
        entries.push({ key, val });
      }
      return { kind: "map", entries };
    }
    case ScValType.Address:
      return readScAddress(reader);
    default:
      throw new XdrError(`unsupported ScValType discriminant: ${tag}`);
  }
}

export function encodeScValXdr(node: ScValNode): Uint8Array {
  const writer = new XdrWriter();
  writeScVal(writer, node);
  return writer.toBytes();
}

export function decodeScValXdr(bytes: Uint8Array): ScValNode {
  const reader = new XdrReader(bytes);
  const val = readScVal(reader);
  reader.assertFullyConsumed();
  return val;
}

export function encodeScValBase64(node: ScValNode): string {
  return bytesToBase64(encodeScValXdr(node));
}

export function decodeScValBase64(base64: string): ScValNode {
  return decodeScValXdr(base64ToBytes(base64));
}

// -------------------------------------------------- ContractEvent encode / decode

function eventTypeToCode(kind: ContractEventKind): number {
  switch (kind) {
    case "system":
      return ContractEventTypeCode.System;
    case "contract":
      return ContractEventTypeCode.Contract;
    case "diagnostic":
      return ContractEventTypeCode.Diagnostic;
  }
}

function codeToEventType(code: number): ContractEventKind {
  switch (code) {
    case ContractEventTypeCode.System:
      return "system";
    case ContractEventTypeCode.Contract:
      return "contract";
    case ContractEventTypeCode.Diagnostic:
      return "diagnostic";
    default:
      throw new XdrError(`unsupported ContractEventType discriminant: ${code}`);
  }
}

export function encodeContractEventXdr(event: RawContractEvent): Uint8Array {
  const writer = new XdrWriter(256);
  writer.writeU32(0); // ExtensionPoint::V0
  if (event.contractId !== undefined) {
    const decoded = decodeStrkey(event.contractId);
    if (decoded.kind !== "contract") {
      throw new XdrError(`ContractEvent contractId must be a C... strkey, got ${decoded.kind}`);
    }
    writer.writeBool(true);
    writer.writeFixedOpaque(decoded.contractId);
  } else {
    writer.writeBool(false);
  }
  writer.writeU32(eventTypeToCode(event.eventType));
  writer.writeU32(0); // ContractEventBody::V0
  writer.writeU32(event.topics.length);
  for (const topic of event.topics) {
    writeScVal(writer, topic);
  }
  writeScVal(writer, event.data);
  return writer.toBytes();
}

export function decodeContractEventXdr(bytes: Uint8Array): RawContractEvent {
  const reader = new XdrReader(bytes);
  const ext = reader.readU32();
  if (ext !== 0) {
    throw new XdrError(`unsupported ContractEvent ExtensionPoint: ${ext}`);
  }
  const hasContractId = reader.readBool();
  const contractId = hasContractId ? encodeContract(reader.readFixedOpaque(32)) : undefined;
  const eventType = codeToEventType(reader.readU32());
  const bodyVer = reader.readU32();
  if (bodyVer !== 0) {
    throw new XdrError(`unsupported ContractEventBody version: ${bodyVer}`);
  }
  const topicCount = reader.readU32();
  if (topicCount > 16) {
    throw new XdrError(`ContractEvent topic count ${topicCount} exceeds limit`);
  }
  const topics: ScValNode[] = [];
  for (let i = 0; i < topicCount; i++) {
    topics.push(readScVal(reader));
  }
  const data = readScVal(reader);
  reader.assertFullyConsumed();

  return contractId !== undefined
    ? { contractId, eventType, topics, data }
    : { eventType, topics, data };
}

export function encodeContractEventBase64(event: RawContractEvent): string {
  return bytesToBase64(encodeContractEventXdr(event));
}

export function decodeContractEventBase64(base64: string): RawContractEvent {
  return decodeContractEventXdr(base64ToBytes(base64));
}

// -------------------------------------------------- typed ScVal extractors

export function expectScSymbol(node: ScValNode | undefined, label = "value"): string {
  if (!node || node.kind !== "symbol") {
    throw new XdrError(`expected ScVal::Symbol for ${label}, got ${node?.kind ?? "missing"}`);
  }
  return node.value;
}

export function expectScString(node: ScValNode | undefined, label = "value"): string {
  if (!node || node.kind !== "string") {
    throw new XdrError(`expected ScVal::String for ${label}, got ${node?.kind ?? "missing"}`);
  }
  return node.value;
}

export function expectScBool(node: ScValNode | undefined, label = "value"): boolean {
  if (!node || node.kind !== "bool") {
    throw new XdrError(`expected ScVal::Bool for ${label}, got ${node?.kind ?? "missing"}`);
  }
  return node.value;
}

export function expectScU32(node: ScValNode | undefined, label = "value"): number {
  if (!node || node.kind !== "u32") {
    throw new XdrError(`expected ScVal::U32 for ${label}, got ${node?.kind ?? "missing"}`);
  }
  return node.value;
}

export function expectScU64(node: ScValNode | undefined, label = "value"): bigint {
  if (!node || node.kind !== "u64") {
    throw new XdrError(`expected ScVal::U64 for ${label}, got ${node?.kind ?? "missing"}`);
  }
  return node.value;
}

export function expectScI128(node: ScValNode | undefined, label = "value"): bigint {
  if (!node || node.kind !== "i128") {
    throw new XdrError(`expected ScVal::I128 for ${label}, got ${node?.kind ?? "missing"}`);
  }
  return node.value;
}

export function expectScBytes(
  node: ScValNode | undefined,
  expectedLength?: number,
  label = "value",
): Uint8Array {
  if (!node || node.kind !== "bytes") {
    throw new XdrError(`expected ScVal::Bytes for ${label}, got ${node?.kind ?? "missing"}`);
  }
  if (expectedLength !== undefined && node.value.length !== expectedLength) {
    throw new XdrError(
      `expected ${expectedLength} bytes for ${label}, got ${node.value.length}`,
    );
  }
  return node.value;
}

export function expectScAddress(
  node: ScValNode | undefined,
  label = "value",
): Extract<ScValNode, { kind: "address" }> {
  if (!node || node.kind !== "address") {
    throw new XdrError(`expected ScVal::Address for ${label}, got ${node?.kind ?? "missing"}`);
  }
  return node;
}

/**
 * Indexes a Soroban `ScVal::Map` whose keys are `ScVal::Symbol` entries,
 * rejecting duplicate keys or non-symbol map keys.
 */
export function expectScSymbolMap(
  node: ScValNode | undefined,
  label = "event data",
): ReadonlyMap<string, ScValNode> {
  if (!node || node.kind !== "map") {
    throw new XdrError(`expected ScVal::Map for ${label}, got ${node?.kind ?? "missing"}`);
  }
  const map = new Map<string, ScValNode>();
  for (const entry of node.entries) {
    const key = expectScSymbol(entry.key, `${label} map key`);
    if (map.has(key)) {
      throw new XdrError(`duplicate symbol key "${key}" in ${label}`);
    }
    map.set(key, entry.val);
  }
  return map;
}
