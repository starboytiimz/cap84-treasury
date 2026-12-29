import { buildTreasuryTransaction, simulateTreasuryTransaction, TreasuryClient } from "@cap84-treasury/sdk";
import type { TreasurySimulation } from "@cap84-treasury/sdk";
import { TransactionBuilder } from "@stellar/stellar-sdk";
import type { rpc } from "@stellar/stellar-sdk";
import { preflight, describePreflight } from "./addresses.js";
import type { Wallet, WalletSession } from "./wallet.js";

export type DepositMode = "treasury" | "direct";

export interface DepositRequest {
  readonly treasury: string;
  readonly token: string;
  readonly destination: string;
  readonly amount: bigint;
  readonly mode: DepositMode;
}

export type RpcServer = Pick<rpc.Server, "getAccount" | "simulateTransaction" | "sendTransaction" | "getTransaction">;

export class DepositFlowError extends Error {
  constructor(message: string, readonly stage: "preflight" | "simulate" | "sign" | "submit" | "confirm") {
    super(message);
    this.name = "DepositFlowError";
  }
}

/** Builds the unsigned invocation for a deposit after checking the destination routes to this treasury. */
export async function prepareDeposit(
  server: Pick<RpcServer, "getAccount" | "simulateTransaction">,
  session: WalletSession,
  request: DepositRequest,
): Promise<Extract<TreasurySimulation, { status: "ready" }>> {
  const check = preflight(request.treasury, request.destination);
  if (!check.ok) throw new DepositFlowError(describePreflight(check), "preflight");

  const client = new TreasuryClient(request.treasury);
  const operation =
    request.mode === "direct"
      ? client.directDeposit(session.address, request.token, request.destination, request.amount)
      : client.deposit(session.address, request.token, request.destination, request.amount);
  const account = await server.getAccount(session.address);
  const unsigned = buildTreasuryTransaction(operation, {
    source: session.address,
    sequence: BigInt(account.sequenceNumber()),
    networkPassphrase: session.networkPassphrase,
  });
  const simulated = await simulateTreasuryTransaction(server, unsigned);
  if (simulated.status === "rejected") {
    throw new DepositFlowError(`Simulation rejected: ${simulated.simulation.error}`, "simulate");
  }
  if (simulated.status === "restore_required") {
    throw new DepositFlowError("Contract state has expired and must be restored before depositing", "simulate");
  }
  return simulated;
}

export interface DepositReceipt {
  readonly hash: string;
  readonly ledger: number;
}

const POLL_INTERVAL_MS = 1_500;

/** Signs with the wallet, submits, and polls until the transaction is final. */
export async function submitDeposit(
  server: Pick<RpcServer, "sendTransaction" | "getTransaction">,
  wallet: Wallet,
  session: WalletSession,
  prepared: Extract<TreasurySimulation, { status: "ready" }>,
  options: { readonly attempts?: number; readonly sleep?: (ms: number) => Promise<void> } = {},
): Promise<DepositReceipt> {
  const sleep = options.sleep ?? ((ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms)));
  let signedXdr: string;
  try {
    signedXdr = await wallet.sign(prepared.transaction.toXDR(), session);
  } catch (error) {
    throw new DepositFlowError((error as Error).message, "sign");
  }
  const signed = TransactionBuilder.fromXDR(signedXdr, session.networkPassphrase);
  const sent = await server.sendTransaction(signed);
  if (sent.status === "ERROR" || sent.status === "TRY_AGAIN_LATER") {
    throw new DepositFlowError(`Network rejected the transaction (${sent.status})`, "submit");
  }
  for (let attempt = 0; attempt < (options.attempts ?? 20); attempt++) {
    const result = await server.getTransaction(sent.hash);
    if (result.status === "SUCCESS") return { hash: sent.hash, ledger: result.ledger };
    if (result.status === "FAILED") throw new DepositFlowError(`Transaction ${sent.hash} failed on-chain`, "confirm");
    await sleep(POLL_INTERVAL_MS);
  }
  throw new DepositFlowError(`Transaction ${sent.hash} was not confirmed in time`, "confirm");
}
