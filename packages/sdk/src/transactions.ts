import {
  Account,
  BASE_FEE,
  Contract,
  TransactionBuilder,
  rpc,
  xdr,
} from "@stellar/stellar-sdk";
import { Transaction } from "@stellar/stellar-sdk";
import {
  assertValidAccountLabel,
  MAX_BATCH_SIZE,
  MAX_SPLIT_FEE_BPS,
} from "./abi.js";
import type {
  MuxedDepositInput,
  PayoutInput,
  RefAttributionItemInput,
} from "./abi.js";
import { assertValidOutflowBudget } from "./outflow.js";
import type { OutflowBudgetInput } from "./outflow.js";
import { preflightDepositDestination } from "./routing.js";
import { decodeStrkey } from "./strkey.js";
import {
  encodeScValXdr,
  I128_MAX,
  I64_MAX,
  scAddress,
  scBytes,
  scI128,
  scString,
  scSymbolMap,
  scU32,
  scU64,
  scVec,
  scVoid,
  validateScSymbol,
} from "./xdr.js";
import type { ScValNode } from "./xdr.js";

function plainAddress(address: string): ScValNode {
  const kind = decodeStrkey(address).kind;
  if (kind !== "account" && kind !== "contract") {
    throw new RangeError("expected a plain account or contract address");
  }
  return scAddress(address);
}

function tokenAddress(token: string): ScValNode {
  if (decodeStrkey(token).kind !== "contract")
    throw new RangeError("token must be a contract address");
  return scAddress(token);
}

function accountId(id: bigint): ScValNode {
  if (typeof id !== "bigint" || id <= 0n)
    throw new RangeError("treasury account ID must be positive");
  return scU64(id);
}

function positiveAmount(amount: bigint): ScValNode {
  if (typeof amount !== "bigint" || amount <= 0n)
    throw new RangeError("amount must be positive");
  return scI128(amount);
}

export interface SplitRuleInput {
  readonly shares: readonly {
    readonly accountId: bigint;
    readonly basisPoints: number;
  }[];
  readonly feeAccountId?: bigint;
  readonly feeBasisPoints: number;
}

function batch(items: readonly { readonly amount: bigint }[]): void {
  if (items.length === 0 || items.length > MAX_BATCH_SIZE) {
    throw new RangeError(`batch must contain 1 to ${MAX_BATCH_SIZE} items`);
  }
  let total = 0n;
  for (const item of items) {
    positiveAmount(item.amount);
    total += item.amount;
  }
  if (total > I128_MAX) throw new RangeError("batch amount exceeds i128");
}

/** Constructs ABI-compatible operations. The contract remains authoritative for state and authorization. */
export class TreasuryClient {
  private readonly contract: Contract;

  constructor(readonly contractId: string) {
    if (decodeStrkey(contractId).kind !== "contract") {
      throw new RangeError("treasury must be a plain contract address");
    }
    this.contract = new Contract(contractId);
  }

  /** General entry point for additional treasury methods using the existing wire codec. */
  call(method: string, ...args: ScValNode[]): xdr.Operation {
    validateScSymbol(method);
    return this.contract.call(
      method,
      ...args.map((arg) => xdr.ScVal.fromXdr(encodeScValXdr(arg))),
    );
  }

  private depositAddress(to: string): ScValNode {
    const routing = preflightDepositDestination(this.contractId, to);
    if (!routing.ok)
      throw new RangeError(
        `invalid treasury deposit destination: ${routing.reason}`,
      );
    return scAddress(to);
  }

  openAccount(owner: string, label?: string): xdr.Operation {
    if (label === undefined)
      return this.call("open_account", plainAddress(owner));
    assertValidAccountLabel(label);
    return this.call(
      "open_account_labeled",
      plainAddress(owner),
      scString(label),
    );
  }

  deposit(
    from: string,
    token: string,
    to: string,
    amount: bigint,
  ): xdr.Operation {
    return this.call(
      "deposit",
      plainAddress(from),
      tokenAddress(token),
      this.depositAddress(to),
      positiveAmount(amount),
    );
  }

  /** Direct SEP-41 transfer to a W... address for subsequent receipt attribution. */
  directDeposit(
    from: string,
    token: string,
    to: string,
    amount: bigint,
  ): xdr.Operation {
    tokenAddress(token);
    return new Contract(token).call(
      "transfer",
      ...[
        plainAddress(from),
        this.depositAddress(to),
        positiveAmount(amount),
      ].map((arg) => xdr.ScVal.fromXdr(encodeScValXdr(arg))),
    );
  }

  depositBatch(
    from: string,
    token: string,
    deposits: readonly MuxedDepositInput[],
  ): xdr.Operation {
    batch(deposits);
    return this.call(
      "deposit_batch",
      plainAddress(from),
      tokenAddress(token),
      scVec(
        deposits.map((item) =>
          scSymbolMap({
            to: this.depositAddress(item.to),
            amount: positiveAmount(item.amount),
          }),
        ),
      ),
    );
  }

  withdraw(
    id: bigint,
    token: string,
    to: string,
    amount: bigint,
  ): xdr.Operation {
    return this.call(
      "withdraw",
      accountId(id),
      tokenAddress(token),
      scAddress(to),
      positiveAmount(amount),
    );
  }

  withdrawAs(
    caller: string,
    id: bigint,
    token: string,
    to: string,
    amount: bigint,
  ): xdr.Operation {
    return this.call(
      "withdraw_as",
      plainAddress(caller),
      accountId(id),
      tokenAddress(token),
      scAddress(to),
      positiveAmount(amount),
    );
  }

  withdrawBatch(
    caller: string,
    id: bigint,
    token: string,
    payouts: readonly PayoutInput[],
  ): xdr.Operation {
    batch(payouts);
    return this.call(
      "withdraw_batch",
      plainAddress(caller),
      accountId(id),
      tokenAddress(token),
      scVec(
        payouts.map((item) =>
          scSymbolMap({
            to: scAddress(item.to),
            amount: positiveAmount(item.amount),
          }),
        ),
      ),
    );
  }

  transferInternal(
    caller: string,
    id: bigint,
    token: string,
    to: string,
    amount: bigint,
  ): xdr.Operation {
    return this.call(
      "transfer_internal",
      plainAddress(caller),
      accountId(id),
      tokenAddress(token),
      this.depositAddress(to),
      positiveAmount(amount),
    );
  }

  attributeBatchWithRef(
    token: string,
    items: readonly RefAttributionItemInput[],
  ): xdr.Operation {
    batch(items);
    return this.call(
      "attribute_batch_with_ref",
      tokenAddress(token),
      scVec(
        items.map((item) => {
          if (item.externalRef.length !== 32)
            throw new RangeError("attribution reference must contain 32 bytes");
          return scSymbolMap({
            external_ref: scBytes(item.externalRef),
            account_id: accountId(item.accountId),
            amount: positiveAmount(item.amount),
          });
        }),
      ),
    );
  }

  /** Owner-authorised rolling outflow cap; `maxAmount = 0n` clears the budget. */
  setOutflowBudget(
    id: bigint,
    token: string,
    budget: OutflowBudgetInput,
  ): xdr.Operation {
    assertValidOutflowBudget(budget);
    return this.call(
      "set_outflow_budget",
      accountId(id),
      tokenAddress(token),
      scU32(budget.windowLedgers),
      scI128(budget.maxAmount),
    );
  }

  outflowBudget(id: bigint, token: string): xdr.Operation {
    return this.call("outflow_budget", accountId(id), tokenAddress(token));
  }

  outflowRemaining(id: bigint, token: string): xdr.Operation {
    return this.call("outflow_remaining", accountId(id), tokenAddress(token));
  }

  balanceOf(id: bigint, token: string): xdr.Operation {
    return this.call("balance_of", accountId(id), tokenAddress(token));
  }

  setSplitRule(id: bigint, rule?: SplitRuleInput): xdr.Operation {
    if (rule === undefined)
      return this.call("set_split_rule", accountId(id), scVoid());
    const { shares, feeBasisPoints, feeAccountId } = rule;
    const hasFee = feeAccountId !== undefined;
    if (
      shares.length === 0 ||
      shares.length + Number(hasFee) > MAX_BATCH_SIZE ||
      !Number.isInteger(feeBasisPoints) ||
      (hasFee
        ? feeBasisPoints < 1 || feeBasisPoints > MAX_SPLIT_FEE_BPS
        : feeBasisPoints !== 0)
    ) {
      throw new RangeError("invalid split rule size or fee");
    }
    const seen = new Set([id]);
    let sum = feeBasisPoints;
    if (feeAccountId !== undefined) {
      accountId(feeAccountId);
      if (seen.has(feeAccountId))
        throw new RangeError("split destinations must be distinct from source");
      seen.add(feeAccountId);
    }
    const encodedShares = shares.map((share) => {
      if (
        seen.has(share.accountId) ||
        !Number.isInteger(share.basisPoints) ||
        share.basisPoints < 1 ||
        share.basisPoints > 10_000
      ) {
        throw new RangeError("invalid or duplicate split share");
      }
      seen.add(share.accountId);
      sum += share.basisPoints;
      return scSymbolMap({
        account_id: accountId(share.accountId),
        basis_points: scU32(share.basisPoints),
      });
    });
    if (sum !== 10_000)
      throw new RangeError(
        "split shares and fee must sum to 10000 basis points",
      );
    return this.call(
      "set_split_rule",
      accountId(id),
      scSymbolMap({
        shares: scVec(encodedShares),
        fee_account_id:
          feeAccountId === undefined ? scVoid() : accountId(feeAccountId),
        fee_basis_points: scU32(feeBasisPoints),
      }),
    );
  }

  quoteSplit(id: bigint, amount: bigint): xdr.Operation {
    return this.call("quote_split", accountId(id), positiveAmount(amount));
  }

  executeSplit(
    caller: string,
    id: bigint,
    token: string,
    amount: bigint,
  ): xdr.Operation {
    return this.call(
      "execute_split",
      plainAddress(caller),
      accountId(id),
      tokenAddress(token),
      positiveAmount(amount),
    );
  }
}

export interface TreasuryTransactionOptions {
  readonly source: string;
  /** Current on-chain sequence, before the transaction increment. */
  readonly sequence: bigint;
  readonly networkPassphrase: string;
  readonly fee?: string;
  readonly timeoutSeconds?: number;
}

/** Builds a fresh, unsigned single-invocation Soroban transaction. */
export function buildTreasuryTransaction(
  operation: xdr.Operation,
  options: TreasuryTransactionOptions,
): Transaction {
  if (
    operation.body.type !== "invokeHostFunction" ||
    operation.body.invokeHostFunctionOp.hostFunction.type !==
      "hostFunctionTypeInvokeContract"
  ) {
    throw new TypeError("expected a contract invocation operation");
  }
  if (
    typeof options.sequence !== "bigint" ||
    options.sequence < 0n ||
    options.sequence >= I64_MAX
  )
    throw new RangeError("invalid source sequence");
  if (options.networkPassphrase.length === 0)
    throw new RangeError("network passphrase is required");
  const fee = options.fee ?? BASE_FEE;
  if (
    !/^\d+$/.test(fee) ||
    BigInt(fee) < BigInt(BASE_FEE) ||
    BigInt(fee) > 0xffff_ffffn
  ) {
    throw new RangeError("invalid inclusion fee");
  }
  const timeout = options.timeoutSeconds ?? 60;
  if (!Number.isSafeInteger(timeout) || timeout <= 0)
    throw new RangeError("timeout must be a positive integer");
  return new TransactionBuilder(
    new Account(options.source, options.sequence.toString()),
    {
      fee,
      networkPassphrase: options.networkPassphrase,
    },
  )
    .addOperation(operation)
    .setTimeout(timeout)
    .build();
}

export type TreasurySimulation =
  | {
      readonly status: "ready";
      readonly transaction: Transaction;
      readonly simulation: rpc.Api.SimulateTransactionSuccessResponse;
    }
  | {
      readonly status: "restore_required";
      readonly simulation: rpc.Api.SimulateTransactionRestoreResponse;
    }
  | {
      readonly status: "rejected";
      readonly simulation: rpc.Api.SimulateTransactionErrorResponse;
    };

/** Simulates and assembles a fresh invocation with RPC resource and authorization data. */
export async function simulateTreasuryTransaction(
  server: Pick<rpc.Server, "simulateTransaction">,
  transaction: Transaction,
): Promise<TreasurySimulation> {
  const operation = transaction.operations[0];
  if (
    transaction.signatures.length !== 0 ||
    transaction.operations.length !== 1 ||
    operation?.type !== "invokeHostFunction" ||
    operation.func.type !== "hostFunctionTypeInvokeContract" ||
    (operation.auth?.length ?? 0) !== 0 ||
    transaction.tx.ext.type === "sorobanData"
  ) {
    throw new TypeError(
      "expected a fresh unsigned invocation without authorization entries",
    );
  }
  const snapshot = new Transaction(
    transaction.toEnvelope(),
    transaction.networkPassphrase,
  );
  const simulation = await server.simulateTransaction(snapshot);
  if (rpc.Api.isSimulationError(simulation))
    return { status: "rejected", simulation };
  if (rpc.Api.isSimulationRestore(simulation))
    return { status: "restore_required", simulation };
  if (!rpc.Api.isSimulationSuccess(simulation) || !simulation.result) {
    throw new Error("RPC simulation did not return an invocation result");
  }
  return {
    status: "ready",
    transaction: rpc.assembleTransaction(snapshot, simulation).build(),
    simulation,
  };
}
