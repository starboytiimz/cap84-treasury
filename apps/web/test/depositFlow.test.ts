import { encodeContract, toMuxedContract } from "@cap84-treasury/sdk";
import { Account, Keypair, Networks, TransactionBuilder, Operation, BASE_FEE } from "@stellar/stellar-sdk";
import { describe, expect, it, vi } from "vitest";
import { DepositFlowError, prepareDeposit, submitDeposit } from "../src/lib/depositFlow.js";
import type { Wallet, WalletSession } from "../src/lib/wallet.js";

const treasury = encodeContract(new Uint8Array(32).fill(7));
const token = encodeContract(new Uint8Array(32).fill(5));
const keypair = Keypair.fromRawEd25519Seed(Buffer.alloc(32, 1));
const session: WalletSession = { address: keypair.publicKey(), networkPassphrase: Networks.TESTNET };

const request = (destination: string) => ({ treasury, token, destination, amount: 10n, mode: "treasury" as const });

function server(simulation: unknown) {
  return {
    getAccount: vi.fn(async () => new Account(session.address, "100")),
    simulateTransaction: vi.fn(async () => simulation),
  } as never;
}

describe("prepareDeposit", () => {
  it("refuses an unmuxed destination before touching the network", async () => {
    const rpc = server({});
    await expect(prepareDeposit(rpc, session, request(treasury))).rejects.toMatchObject({ stage: "preflight" });
    expect((rpc as { getAccount: unknown }).getAccount).not.toHaveBeenCalled();
  });

  it("builds a deposit() invocation at the next sequence and sends it to simulation", async () => {
    const rpc = server({ error: "HostError: Error(Contract, #3)", events: [], _parsed: true });
    const dest = toMuxedContract(treasury, 4n);
    await expect(prepareDeposit(rpc, session, request(dest))).rejects.toMatchObject({
      stage: "simulate",
      message: expect.stringContaining("Error(Contract, #3)"),
    });
    const sent = (rpc as { simulateTransaction: { mock: { calls: [{ sequence: string; operations: { func: { invokeContract: { functionName: Buffer } } }[] }][] } } })
      .simulateTransaction.mock.calls[0]![0];
    expect(sent.sequence).toBe("101");
    expect(sent.operations[0]!.func.invokeContract.functionName.toString()).toBe("deposit");
  });

  it("uses the token transfer for direct mode", async () => {
    const rpc = server({ error: "x", events: [], _parsed: true });
    await expect(
      prepareDeposit(rpc, session, { ...request(toMuxedContract(treasury, 4n)), mode: "direct" }),
    ).rejects.toBeInstanceOf(DepositFlowError);
    const sent = (rpc as { simulateTransaction: { mock: { calls: [{ operations: { func: { invokeContract: { functionName: Buffer } } }[] }][] } } })
      .simulateTransaction.mock.calls[0]![0];
    expect(sent.operations[0]!.func.invokeContract.functionName.toString()).toBe("transfer");
  });

  it("reports expired state", async () => {
    const rpc = server({ result: { auth: [], retval: {} }, transactionData: {}, restorePreamble: { minResourceFee: "1", transactionData: {} }, events: [], _parsed: true });
    await expect(prepareDeposit(rpc, session, request(toMuxedContract(treasury, 4n)))).rejects.toThrow(/restored/);
  });
});

function readyTx() {
  const tx = new TransactionBuilder(new Account(session.address, "1"), { fee: BASE_FEE, networkPassphrase: session.networkPassphrase })
    .addOperation(Operation.bumpSequence({ bumpTo: "5" }))
    .setTimeout(30)
    .build();
  return { status: "ready", transaction: tx, simulation: {} } as never;
}

function signingWallet(): Wallet {
  return {
    connect: async () => session,
    sign: async (xdr) => {
      const tx = TransactionBuilder.fromXDR(xdr, session.networkPassphrase);
      tx.sign(keypair);
      return tx.toXDR();
    },
  };
}

describe("submitDeposit", () => {
  const sleep = async () => {};

  it("polls until success and returns the receipt", async () => {
    const getTransaction = vi
      .fn()
      .mockResolvedValueOnce({ status: "NOT_FOUND" })
      .mockResolvedValueOnce({ status: "SUCCESS", ledger: 321 });
    const sendTransaction = vi.fn(async (tx: { signatures: unknown[] }) => {
      expect(tx.signatures).toHaveLength(1);
      return { status: "PENDING", hash: "abc" };
    });
    const receipt = await submitDeposit({ sendTransaction, getTransaction } as never, signingWallet(), session, readyTx(), { sleep });
    expect(receipt).toEqual({ hash: "abc", ledger: 321 });
    expect(getTransaction).toHaveBeenCalledTimes(2);
  });

  it("maps wallet refusal to the sign stage without submitting", async () => {
    const sendTransaction = vi.fn();
    const wallet: Wallet = { connect: async () => session, sign: async () => { throw new Error("User declined"); } };
    await expect(submitDeposit({ sendTransaction, getTransaction: vi.fn() } as never, wallet, session, readyTx(), { sleep }))
      .rejects.toMatchObject({ stage: "sign", message: "User declined" });
    expect(sendTransaction).not.toHaveBeenCalled();
  });

  it("fails on rejected submission, on-chain failure and timeout", async () => {
    const wallet = signingWallet();
    await expect(
      submitDeposit({ sendTransaction: async () => ({ status: "ERROR", hash: "h" }), getTransaction: vi.fn() } as never, wallet, session, readyTx(), { sleep }),
    ).rejects.toMatchObject({ stage: "submit" });
    await expect(
      submitDeposit({ sendTransaction: async () => ({ status: "PENDING", hash: "h" }), getTransaction: async () => ({ status: "FAILED" }) } as never, wallet, session, readyTx(), { sleep }),
    ).rejects.toMatchObject({ stage: "confirm", message: expect.stringContaining("failed on-chain") });
    await expect(
      submitDeposit({ sendTransaction: async () => ({ status: "PENDING", hash: "h" }), getTransaction: async () => ({ status: "NOT_FOUND" }) } as never, wallet, session, readyTx(), { attempts: 3, sleep }),
    ).rejects.toMatchObject({ stage: "confirm", message: expect.stringContaining("not confirmed") });
  });
});
