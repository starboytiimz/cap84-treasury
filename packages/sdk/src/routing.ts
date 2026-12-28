import { FIRST_ACCOUNT_ID, TreasuryErrorCode } from "./abi.js";
import type { TreasuryErrorCodeNumber, TreasuryErrorName } from "./abi.js";
import { toMuxedContract } from "./muxed.js";
import {
  assertU64,
  decodeStrkey,
  encodeAccount,
  encodeContract,
  StrkeyError,
} from "./strkey.js";

export type DepositRoutingPreflight =
  | {
      readonly ok: true;
      readonly treasuryContract: string;
      readonly accountId: bigint;
      readonly muxedAddress: string;
    }
  | {
      readonly ok: false;
      readonly reason: "invalid_strkey";
      readonly message: string;
    }
  | {
      readonly ok: false;
      readonly reason: "not_muxed";
      readonly contractError: Extract<TreasuryErrorName, "NotMuxed">;
      readonly code: TreasuryErrorCodeNumber;
    }
  | {
      readonly ok: false;
      readonly reason: "wrong_treasury";
      readonly contractError: Extract<TreasuryErrorName, "WrongTreasury">;
      readonly code: TreasuryErrorCodeNumber;
      readonly actualBaseAddress: string;
    }
  | {
      readonly ok: false;
      readonly reason: "reserved_zero_id";
      readonly contractError: Extract<TreasuryErrorName, "UnknownAccount">;
      readonly code: TreasuryErrorCodeNumber;
    };

export interface DerivedSubAccountAddress {
  readonly id: bigint;
  readonly muxedAddress: string;
}

function assertTreasuryContract(treasuryContract: string): string {
  const decoded = decodeStrkey(treasuryContract);
  if (decoded.kind !== "contract") {
    throw new StrkeyError(`treasury address must be a C... contract strkey, got ${decoded.kind}`);
  }
  return encodeContract(decoded.contractId);
}

/**
 * Off-chain pre-flight check matching the destination routing rules of
 * `Treasury::deposit` and `Treasury::transfer_internal`.
 *
 * Distinguishes malformed strkeys, unmuxed `G...`/`C...` addresses (`NotMuxed`),
 * `M...` or foreign-contract `W...` addresses (`WrongTreasury`), and reserved
 * routing id `0` (`UnknownAccount`) before any RPC simulation is needed.
 */
export function preflightDepositDestination(
  treasuryContract: string,
  destination: string,
): DepositRoutingPreflight {
  const expectedTreasury = assertTreasuryContract(treasuryContract);
  let decoded;
  try {
    decoded = decodeStrkey(destination);
  } catch (error) {
    return {
      ok: false,
      reason: "invalid_strkey",
      message: (error as Error).message,
    };
  }

  switch (decoded.kind) {
    case "account":
    case "contract":
      return {
        ok: false,
        reason: "not_muxed",
        contractError: "NotMuxed",
        code: TreasuryErrorCode.NotMuxed,
      };
    case "muxedAccount":
      return {
        ok: false,
        reason: "wrong_treasury",
        contractError: "WrongTreasury",
        code: TreasuryErrorCode.WrongTreasury,
        actualBaseAddress: encodeAccount(decoded.key),
      };
    case "muxedContract": {
      const actualContract = encodeContract(decoded.contractId);
      if (actualContract !== expectedTreasury) {
        return {
          ok: false,
          reason: "wrong_treasury",
          contractError: "WrongTreasury",
          code: TreasuryErrorCode.WrongTreasury,
          actualBaseAddress: actualContract,
        };
      }
      if (decoded.id < FIRST_ACCOUNT_ID) {
        return {
          ok: false,
          reason: "reserved_zero_id",
          contractError: "UnknownAccount",
          code: TreasuryErrorCode.UnknownAccount,
        };
      }
      return {
        ok: true,
        treasuryContract: expectedTreasury,
        accountId: decoded.id,
        muxedAddress: destination,
      };
    }
  }
}

/**
 * Returns `true` iff `candidate` is a valid CAP-0084 `W...` address belonging to
 * `treasuryContract` with a non-reserved routing id (`>= 1`).
 */
export function isSubAccountOf(treasuryContract: string, candidate: string): boolean {
  return preflightDepositDestination(treasuryContract, candidate).ok;
}

/**
 * Deterministically derives a contiguous sequence of `count` (`0..=1000`) `W...`
 * sub-account deposit addresses starting at `startId` (`>= 1`).
 */
export function deriveSubAccountRange(
  treasuryContract: string,
  startId: bigint | number,
  count: number,
): ReadonlyArray<DerivedSubAccountAddress> {
  const canonicalTreasury = assertTreasuryContract(treasuryContract);
  if (typeof startId === "number" && !Number.isSafeInteger(startId)) {
    throw new StrkeyError("numeric start ID must be a safe integer; use bigint for larger IDs");
  }
  const first = typeof startId === "number" ? BigInt(startId) : startId;
  assertU64(first);
  if (first < FIRST_ACCOUNT_ID) {
    throw new RangeError(`startId must be >= ${FIRST_ACCOUNT_ID}, got ${first}`);
  }
  if (!Number.isInteger(count) || count < 0 || count > 1_000) {
    throw new RangeError(`count must be an integer in 0..=1000, got ${count}`);
  }
  if (count === 0) return [];
  assertU64(first + BigInt(count - 1));

  const out: DerivedSubAccountAddress[] = [];
  for (let offset = 0; offset < count; offset++) {
    const id = first + BigInt(offset);
    out.push({
      id,
      muxedAddress: toMuxedContract(canonicalTreasury, id),
    });
  }
  return out;
}
