import { base32Decode, base32Encode } from "./base32.js";
import { crc16xmodem } from "./crc16.js";

/** Strkey version bytes (type << 3), see SEP-23 and CAP-0084. */
export const VersionByte = {
  Account: 6 << 3, // G...
  MuxedAccount: 12 << 3, // M...
  Contract: 2 << 3, // C...
  MuxedContract: 22 << 3, // W...
} as const;

export type StrkeyKind = "account" | "muxedAccount" | "contract" | "muxedContract";

export type Strkey =
  | { kind: "account"; key: Uint8Array }
  | { kind: "contract"; contractId: Uint8Array }
  | { kind: "muxedAccount"; key: Uint8Array; id: bigint }
  | { kind: "muxedContract"; contractId: Uint8Array; id: bigint };

export class StrkeyError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "StrkeyError";
  }
}

export const U64_MAX = 0xffff_ffff_ffff_ffffn;

export function assertU64(id: bigint): void {
  if (typeof id !== "bigint" || id < 0n || id > U64_MAX) {
    throw new StrkeyError(`muxed id out of u64 range: ${String(id)}`);
  }
}

function encodeRaw(version: number, payload: Uint8Array): string {
  const body = new Uint8Array(1 + payload.length);
  body[0] = version;
  body.set(payload, 1);
  const crc = crc16xmodem(body);
  const full = new Uint8Array(body.length + 2);
  full.set(body);
  full[body.length] = crc & 0xff; // little endian
  full[body.length + 1] = crc >>> 8;
  return base32Encode(full);
}

function idToBytes(id: bigint): Uint8Array {
  assertU64(id);
  const out = new Uint8Array(8);
  new DataView(out.buffer).setBigUint64(0, id, false);
  return out;
}

function expectLength(bytes: Uint8Array, length: number, what: string): void {
  if (bytes.length !== length) throw new StrkeyError(`${what} must be ${length} bytes`);
}

export function encodeContract(contractId: Uint8Array): string {
  expectLength(contractId, 32, "contract id");
  return encodeRaw(VersionByte.Contract, contractId);
}

export function encodeAccount(key: Uint8Array): string {
  expectLength(key, 32, "account key");
  return encodeRaw(VersionByte.Account, key);
}

export function encodeMuxedContract(contractId: Uint8Array, id: bigint): string {
  expectLength(contractId, 32, "contract id");
  const payload = new Uint8Array(40);
  payload.set(contractId);
  payload.set(idToBytes(id), 32);
  return encodeRaw(VersionByte.MuxedContract, payload);
}

export function encodeMuxedAccount(key: Uint8Array, id: bigint): string {
  expectLength(key, 32, "account key");
  const payload = new Uint8Array(40);
  payload.set(key);
  payload.set(idToBytes(id), 32);
  return encodeRaw(VersionByte.MuxedAccount, payload);
}

/** Decodes any supported strkey, verifying checksum, version and length. */
export function decodeStrkey(text: string): Strkey {
  if (text !== text.trim() || text !== text.toUpperCase()) {
    throw new StrkeyError("strkey must be upper-case without surrounding whitespace");
  }
  let raw: Uint8Array;
  try {
    raw = base32Decode(text);
  } catch (error) {
    throw new StrkeyError((error as Error).message);
  }
  if (raw.length < 3) throw new StrkeyError("strkey too short");
  const body = raw.subarray(0, raw.length - 2);
  const expected = crc16xmodem(body);
  const actual = raw[raw.length - 2]! | (raw[raw.length - 1]! << 8);
  if (expected !== actual) throw new StrkeyError("strkey checksum mismatch");

  const version = body[0]!;
  const payload = body.slice(1);
  const view = new DataView(payload.buffer, payload.byteOffset, payload.byteLength);
  switch (version) {
    case VersionByte.Account:
      expectLength(payload, 32, "account payload");
      return { kind: "account", key: payload };
    case VersionByte.Contract:
      expectLength(payload, 32, "contract payload");
      return { kind: "contract", contractId: payload };
    case VersionByte.MuxedAccount:
      expectLength(payload, 40, "muxed account payload");
      return { kind: "muxedAccount", key: payload.slice(0, 32), id: view.getBigUint64(32, false) };
    case VersionByte.MuxedContract:
      expectLength(payload, 40, "muxed contract payload");
      return {
        kind: "muxedContract",
        contractId: payload.slice(0, 32),
        id: view.getBigUint64(32, false),
      };
    default:
      throw new StrkeyError(`unsupported strkey version byte 0x${version.toString(16)}`);
  }
}

export function strkeyKind(text: string): StrkeyKind | undefined {
  try {
    return decodeStrkey(text).kind;
  } catch {
    return undefined;
  }
}
