import {
  deriveSubAccountRange,
  FIRST_ACCOUNT_ID,
  parseMuxedContract,
  preflightDepositDestination,
  StrkeyError,
  strkeyKind,
  toMuxedContract,
  U64_MAX,
} from "@cap84-treasury/sdk";
import type { DepositRoutingPreflight, DerivedSubAccountAddress } from "@cap84-treasury/sdk";

export type DecodedAddress =
  | { readonly ok: true; readonly kind: "muxedContract"; readonly contract: string; readonly id: bigint }
  | { readonly ok: true; readonly kind: "account" | "contract" | "muxedAccount"; readonly address: string }
  | { readonly ok: false; readonly message: string };

/** Parses a routing id typed by a person: decimal digits, no sign, within u64. */
export function parseRoutingId(input: string): bigint {
  const text = input.trim();
  if (!/^\d{1,20}$/.test(text)) throw new RangeError("Routing id must be a whole number of up to 20 digits");
  const id = BigInt(text);
  if (id > U64_MAX) throw new RangeError("Routing id exceeds the 64-bit maximum");
  return id;
}

/** Encodes the `W...` deposit address for `contract` and a routing id string. */
export function encodeDepositAddress(contract: string, idText: string): string {
  const id = parseRoutingId(idText);
  if (id < FIRST_ACCOUNT_ID) {
    throw new RangeError(`Routing id ${FIRST_ACCOUNT_ID} is the first valid sub-account; 0 is reserved`);
  }
  return toMuxedContract(contract.trim(), id);
}

/** Classifies any strkey and, for `W...`, splits out contract and routing id. */
export function decodeAddress(input: string): DecodedAddress {
  const text = input.trim();
  try {
    const kind = strkeyKind(text);
    if (kind === "muxedContract") return { ok: true, kind, ...parseMuxedContract(text) };
    if (kind === "account" || kind === "contract" || kind === "muxedAccount") {
      return { ok: true, kind, address: text };
    }
    return { ok: false, message: `Unsupported address type: ${kind}` };
  } catch (error) {
    return { ok: false, message: error instanceof StrkeyError ? error.message : "Not a valid Stellar address" };
  }
}

export interface DepositBatchRequest {
  readonly contract: string;
  readonly startId: string;
  readonly count: string;
}

/** Derives consecutive deposit addresses, validating human-entered inputs. */
export function generateDepositAddresses(request: DepositBatchRequest): readonly DerivedSubAccountAddress[] {
  if (!/^\d{1,4}$/.test(request.count.trim())) throw new RangeError("Count must be a whole number from 1 to 1000");
  const count = Number(request.count);
  if (count < 1 || count > 1000) throw new RangeError("Count must be a whole number from 1 to 1000");
  return deriveSubAccountRange(request.contract.trim(), parseRoutingId(request.startId), count);
}

const PREFLIGHT_MESSAGES: Record<string, string> = {
  not_muxed: "Destination is not a W... address; the treasury rejects unmuxed deposits.",
  wrong_treasury: "Destination belongs to a different treasury.",
  reserved_zero_id: "Routing id 0 is reserved and cannot receive deposits.",
};

export function describePreflight(result: DepositRoutingPreflight): string {
  if (result.ok) return `Routes to sub-account ${result.accountId}`;
  if (result.reason === "invalid_strkey") return result.message;
  return PREFLIGHT_MESSAGES[result.reason] ?? "Destination rejected";
}

export function preflight(contract: string, destination: string): DepositRoutingPreflight {
  return preflightDepositDestination(contract.trim(), destination.trim());
}
