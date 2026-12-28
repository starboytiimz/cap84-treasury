import { MAX_OUTFLOW_WINDOW_LEDGERS } from "./abi.js";
import { I128_MAX } from "./xdr.js";

export interface OutflowBudgetInput {
  readonly windowLedgers: number;
  readonly maxAmount: bigint;
}

export interface OutflowUsageInput {
  readonly windowStart: number;
  readonly spent: bigint;
}

export interface OutflowEvaluation {
  /** Whether the contract would accept a payout of the requested size. */
  readonly allowed: boolean;
  /** Allowance left in the live window before the payout. */
  readonly remaining: bigint;
  /** Ledger at which the live window lapses and the allowance resets. */
  readonly resetsAtLedger: number;
}

/**
 * Mirrors the contract's `set_outflow_budget` validation. A zero cap clears
 * the budget, in which case the window is ignored.
 */
export function assertValidOutflowBudget(budget: OutflowBudgetInput): void {
  const { windowLedgers, maxAmount } = budget;
  if (typeof maxAmount !== "bigint" || maxAmount < 0n || maxAmount > I128_MAX) {
    throw new RangeError("outflow budget cap must be a non-negative i128");
  }
  if (maxAmount === 0n) return;
  if (
    !Number.isInteger(windowLedgers) ||
    windowLedgers < 1 ||
    windowLedgers > MAX_OUTFLOW_WINDOW_LEDGERS
  ) {
    throw new RangeError(
      `outflow budget window must be 1..=${MAX_OUTFLOW_WINDOW_LEDGERS} ledgers`,
    );
  }
}

/**
 * Predicts whether a payout fits the budget at `currentLedger` using the same
 * fixed-window rule as the contract: the window opens at the first payout and
 * the allowance resets once `windowLedgers` ledgers have elapsed.
 */
export function evaluateOutflow(
  budget: OutflowBudgetInput,
  usage: OutflowUsageInput | undefined,
  currentLedger: number,
  amount: bigint,
): OutflowEvaluation {
  assertValidOutflowBudget(budget);
  if (budget.maxAmount === 0n) throw new RangeError("no outflow budget is configured");
  if (typeof amount !== "bigint" || amount <= 0n) {
    throw new RangeError("payout amount must be positive");
  }
  const live =
    usage !== undefined &&
    currentLedger - usage.windowStart < budget.windowLedgers;
  const spent = live ? usage.spent : 0n;
  const remaining = budget.maxAmount - spent;
  return {
    allowed: amount <= remaining,
    remaining,
    resetsAtLedger: live
      ? usage.windowStart + budget.windowLedgers
      : currentLedger + budget.windowLedgers,
  };
}
