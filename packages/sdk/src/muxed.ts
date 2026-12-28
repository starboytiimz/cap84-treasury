import {
  assertU64,
  decodeStrkey,
  encodeContract,
  encodeMuxedContract,
  StrkeyError,
} from "./strkey.js";

export interface MuxedContractAddress {
  /** The treasury's plain `C...` address. */
  contract: string;
  /** The sub-account routing id (memo) carried by the `W...`. */
  id: bigint;
}

/** Builds the `W...` deposit address of sub-account `id` of treasury `contract`. */
export function toMuxedContract(contract: string, id: bigint | number): string {
  if (typeof id === "number" && !Number.isSafeInteger(id)) {
    throw new StrkeyError("numeric routing ID must be a safe integer; use bigint for larger IDs");
  }
  const routing = typeof id === "number" ? BigInt(id) : id;
  assertU64(routing);
  const decoded = decodeStrkey(contract);
  if (decoded.kind !== "contract") {
    throw new StrkeyError(`expected a C... contract address, got ${decoded.kind}`);
  }
  return encodeMuxedContract(decoded.contractId, routing);
}

/** Splits a `W...` back into its `C...` contract and routing id. */
export function parseMuxedContract(muxed: string): MuxedContractAddress {
  const decoded = decodeStrkey(muxed);
  if (decoded.kind !== "muxedContract") {
    throw new StrkeyError(`expected a W... muxed contract address, got ${decoded.kind}`);
  }
  return { contract: encodeContract(decoded.contractId), id: decoded.id };
}

/**
 * Routing id of a deposit destination, or `undefined` when it is not a
 * muxed address (the treasury rejects those with `Error::NotMuxed`).
 */
export function routingIdOf(address: string): bigint | undefined {
  const decoded = decodeStrkey(address);
  return decoded.kind === "muxedContract" || decoded.kind === "muxedAccount"
    ? decoded.id
    : undefined;
}
