import assert from "node:assert/strict";
import { describe, it } from "node:test";
import {
  Address,
  Contract,
  Keypair,
  Networks,
  SorobanDataBuilder,
  Transaction,
  xdr,
} from "@stellar/stellar-sdk";
import type { rpc } from "@stellar/stellar-sdk";
import {
  buildTreasuryTransaction,
  decodeScValXdr,
  deriveSubAccountRange,
  encodeContract,
  evaluateOutflow,
  I128_MAX,
  MAX_BATCH_SIZE,
  MAX_OUTFLOW_WINDOW_LEDGERS,
  scAddress,
  scBytes,
  scI128,
  scString,
  scSymbolMap,
  scU32,
  scU64,
  scVec,
  scVoid,
  simulateTreasuryTransaction,
  toMuxedContract,
  TreasuryClient,
  U64_MAX,
} from "../src/index.js";

const signer = Keypair.fromRawEd25519Seed(new Uint8Array(32).fill(7));
const source = signer.publicKey();
const treasury = encodeContract(new Uint8Array(32).fill(8));
const token = encodeContract(new Uint8Array(32).fill(9));
const destination = toMuxedContract(treasury, U64_MAX);
const client = new TreasuryClient(treasury);
const options = {
  source,
  sequence: 100n,
  networkPassphrase: Networks.TESTNET,
  fee: "250",
};

function invocation(operation: xdr.Operation) {
  assert.equal(operation.body.type, "invokeHostFunction");
  const body = operation.body.invokeHostFunctionOp;
  assert.equal(body.hostFunction.type, "hostFunctionTypeInvokeContract");
  return body.hostFunction.invokeContract;
}

function decodedArguments(operation: xdr.Operation) {
  return invocation(operation).args.map((arg) => decodeScValXdr(arg.toXdr()));
}

function simulationFor(
  transaction: Transaction,
): rpc.Api.SimulateTransactionSuccessResponse {
  const op = transaction.operations[0];
  assert.equal(op?.type, "invokeHostFunction");
  assert.equal(op.func.type, "hostFunctionTypeInvokeContract");
  const auth = new xdr.SorobanAuthorizationEntry({
    credentials: xdr.SorobanCredentials.sorobanCredentialsSourceAccount(),
    rootInvocation: new xdr.SorobanAuthorizedInvocation({
      function:
        xdr.SorobanAuthorizedFunction.sorobanAuthorizedFunctionTypeContractFn(
          op.func.invokeContract,
        ),
      subInvocations: [],
    }),
  });
  return {
    id: "1",
    latestLedger: 765,
    events: [],
    _parsed: true,
    minResourceFee: "1500",
    transactionData: new SorobanDataBuilder()
      .setReadOnly([new Contract(token).getFootprint()])
      .setReadWrite([new Contract(treasury).getFootprint()])
      .setResources(10000, 200, 300)
      .setResourceFee(1500n),
    result: {
      auth: [auth],
      retval: xdr.ScVal.scvI128(new xdr.Int128Parts({ hi: 0n, lo: 123n })),
    },
  };
}

describe("treasury transaction construction", () => {
  it("round-trips full-width W routing and i128 amounts through real SDK envelope XDR", () => {
    const operation = client.deposit(source, token, destination, I128_MAX);
    const tx = buildTreasuryTransaction(operation, options);
    const restored = new Transaction(tx.toXDR(), Networks.TESTNET);
    assert.equal(restored.source, source);
    assert.equal(restored.sequence, "101");
    assert.equal(restored.fee, "250");
    assert.equal(restored.signatures.length, 0);
    assert.equal(restored.operations.length, 1);
    const op = restored.tx.operations[0]!;
    const args = invocation(op);
    assert.equal(
      Address.fromScAddress(args.contractAddress).toString(),
      treasury,
    );
    assert.equal(args.functionName.toString(), "deposit");
    assert.equal(Address.fromScVal(args.args[2]!).toString(), destination);
    assert.deepEqual(decodedArguments(op), [
      scAddress(source),
      scAddress(token),
      scAddress(destination),
      scI128(I128_MAX),
    ]);
    assert.equal(restored.toXDR(), tx.toXDR());
  });

  it("builds a direct SEP-41 transfer against the token contract with a W destination", () => {
    const op = client.directDeposit(source, token, destination, 99n);
    assert.equal(invocation(op).functionName.toString(), "transfer");
    assert.equal(
      Address.fromScAddress(invocation(op).contractAddress).toString(),
      token,
    );
    assert.deepEqual(decodedArguments(op), [
      scAddress(source),
      scAddress(destination),
      scI128(99n),
    ]);
  });

  it("constructs the account, payout, internal routing and split invocation signatures", () => {
    const cases = [
      [client.openAccount(source), "open_account", [scAddress(source)]],
      [
        client.openAccount(source, "Ops"),
        "open_account_labeled",
        [scAddress(source), scString("Ops")],
      ],
      [
        client.withdraw(3n, token, destination, 4n),
        "withdraw",
        [scU64(3n), scAddress(token), scAddress(destination), scI128(4n)],
      ],
      [
        client.withdrawAs(source, 3n, token, source, 4n),
        "withdraw_as",
        [
          scAddress(source),
          scU64(3n),
          scAddress(token),
          scAddress(source),
          scI128(4n),
        ],
      ],
      [
        client.transferInternal(source, 3n, token, destination, 4n),
        "transfer_internal",
        [
          scAddress(source),
          scU64(3n),
          scAddress(token),
          scAddress(destination),
          scI128(4n),
        ],
      ],
      [
        client.balanceOf(3n, token),
        "balance_of",
        [scU64(3n), scAddress(token)],
      ],
      [client.quoteSplit(3n, 4n), "quote_split", [scU64(3n), scI128(4n)]],
      [
        client.executeSplit(source, 3n, token, 4n),
        "execute_split",
        [scAddress(source), scU64(3n), scAddress(token), scI128(4n)],
      ],
    ] as const;
    for (const [op, method, args] of cases) {
      assert.equal(invocation(op).functionName.toString(), method);
      assert.deepEqual(decodedArguments(op), args);
    }
  });

  it("rejects unsafe numeric IDs and preserves bigint routing across the u64 boundary", () => {
    assert.throws(
      () => toMuxedContract(treasury, Number.MAX_SAFE_INTEGER + 1),
      /safe integer/,
    );
    assert.throws(
      () => deriveSubAccountRange(treasury, Number.MAX_SAFE_INTEGER + 1, 1),
      /safe integer/,
    );
    assert.equal(
      deriveSubAccountRange(treasury, U64_MAX, 1)[0]?.muxedAddress,
      destination,
    );
  });

  it("encodes typed batch maps for deposits, payouts and attribution", () => {
    const legs = [
      { to: destination, amount: 123n },
      { to: toMuxedContract(treasury, 2n), amount: 456n },
    ];
    const encoded = scVec(
      legs.map((leg) =>
        scSymbolMap({ to: scAddress(leg.to), amount: scI128(leg.amount) }),
      ),
    );
    assert.deepEqual(
      decodedArguments(client.depositBatch(source, token, legs)),
      [scAddress(source), scAddress(token), encoded],
    );
    assert.deepEqual(
      decodedArguments(client.withdrawBatch(source, 7n, token, legs)),
      [scAddress(source), scU64(7n), scAddress(token), encoded],
    );
    const ref = new Uint8Array(32).fill(1);
    assert.deepEqual(
      decodedArguments(
        client.attributeBatchWithRef(token, [
          { externalRef: ref, accountId: 7n, amount: 123n },
        ]),
      ),
      [
        scAddress(token),
        scVec([
          scSymbolMap({
            external_ref: scBytes(ref),
            account_id: scU64(7n),
            amount: scI128(123n),
          }),
        ]),
      ],
    );
  });

  it("encodes split-rule options and exact Rust field names", () => {
    const rule = {
      shares: [{ accountId: 2n, basisPoints: 9500 }],
      feeAccountId: 3n,
      feeBasisPoints: 500,
    };
    assert.deepEqual(decodedArguments(client.setSplitRule(1n, rule)), [
      scU64(1n),
      scSymbolMap({
        shares: scVec([
          scSymbolMap({ account_id: scU64(2n), basis_points: scU32(9500) }),
        ]),
        fee_account_id: scU64(3n),
        fee_basis_points: scU32(500),
      }),
    ]);
    assert.deepEqual(decodedArguments(client.setSplitRule(1n)), [
      scU64(1n),
      scVoid(),
    ]);
    assert.throws(
      () => client.setSplitRule(1n, { ...rule, feeAccountId: 2n }),
      /duplicate/,
    );
    assert.throws(
      () => client.setSplitRule(1n, { ...rule, feeBasisPoints: 400 }),
      /sum/,
    );
  });

  it("rejects invalid routing, amounts, batch limits and transaction options before RPC", () => {
    for (const to of [
      treasury,
      toMuxedContract(token, 1n),
      toMuxedContract(treasury, 0n),
    ]) {
      assert.throws(() => client.deposit(source, token, to, 1n), /destination/);
    }
    for (const amount of [0n, -1n, I128_MAX + 1n]) {
      assert.throws(() => client.deposit(source, token, destination, amount));
    }
    assert.throws(() => client.depositBatch(source, token, []), /batch/);
    assert.throws(
      () =>
        client.depositBatch(
          source,
          token,
          Array.from({ length: MAX_BATCH_SIZE + 1 }, () => ({
            to: destination,
            amount: 1n,
          })),
        ),
      /batch/,
    );
    assert.throws(
      () =>
        client.depositBatch(source, token, [
          { to: destination, amount: I128_MAX },
          { to: destination, amount: 1n },
        ]),
      /i128/,
    );
    assert.throws(
      () =>
        client.attributeBatchWithRef(token, [
          { externalRef: new Uint8Array(31), accountId: 1n, amount: 1n },
        ]),
      /32 bytes/,
    );
    const op = client.balanceOf(1n, token);
    assert.throws(
      () => buildTreasuryTransaction(op, { ...options, fee: "99" }),
      /fee/,
    );
    assert.throws(
      () => buildTreasuryTransaction(op, { ...options, sequence: -1n }),
      /sequence/,
    );
    assert.throws(
      () => buildTreasuryTransaction(op, { ...options, timeoutSeconds: 0 }),
      /timeout/,
    );
  });
});

describe("RPC preflight and assembly", () => {
  it("assembles the exact simulated invocation, footprint, fee and auth without signing", async () => {
    const tx = buildTreasuryTransaction(
      client.deposit(source, token, destination, 123n),
      options,
    );
    const original = tx.toXDR();
    const simulation = simulationFor(tx);
    const result = await simulateTreasuryTransaction(
      {
        async simulateTransaction(request) {
          assert.equal(request.toXDR(), original);
          return simulation;
        },
      },
      tx,
    );
    assert.equal(result.status, "ready");
    const prepared = result.transaction;
    assert.equal(prepared.fee, "1750");
    assert.equal(prepared.sequence, tx.sequence);
    assert.equal(prepared.signatures.length, 0);
    assert.equal(tx.toXDR(), original);
    const op = prepared.operations[0];
    assert.equal(op?.type, "invokeHostFunction");
    assert.deepEqual(
      op.auth?.map((entry) => entry.toXdr()),
      simulation.result?.auth.map((entry) => entry.toXdr()),
    );
    assert.deepEqual(
      decodedArguments(prepared.tx.operations[0]!),
      decodedArguments(tx.tx.operations[0]!),
    );
    assert.equal(prepared.tx.ext.type, "sorobanData");
    assert.deepEqual(
      prepared.tx.ext.sorobanData.toXdr(),
      simulation.transactionData.build().toXdr(),
    );
    assert.equal(
      new Transaction(prepared.toXDR(), Networks.TESTNET).toXDR(),
      prepared.toXDR(),
    );
  });

  it("returns rejected and restore-required states without assembling a submit-ready transaction", async () => {
    const tx = buildTreasuryTransaction(client.balanceOf(1n, token), options);
    const rejected = await simulateTreasuryTransaction(
      {
        async simulateTransaction() {
          return {
            id: "1",
            latestLedger: 765,
            events: [],
            _parsed: true,
            error: "contract error #5",
          };
        },
      },
      tx,
    );
    assert.equal(rejected.status, "rejected");
    assert.equal("transaction" in rejected, false);
    const success = simulationFor(tx);
    assert.ok(success.result);
    const restore = await simulateTreasuryTransaction(
      {
        async simulateTransaction() {
          return {
            ...success,
            result: success.result!,
            restorePreamble: {
              minResourceFee: "100",
              transactionData: new SorobanDataBuilder(),
            },
          };
        },
      },
      tx,
    );
    assert.equal(restore.status, "restore_required");
    assert.equal("transaction" in restore, false);
  });

  it("rejects signed transactions before making an RPC request", async () => {
    const tx = buildTreasuryTransaction(client.balanceOf(1n, token), options);
    tx.sign(signer);
    await assert.rejects(
      simulateTreasuryTransaction(
        {
          async simulateTransaction() {
            assert.fail("must not simulate a signed transaction");
          },
        },
        tx,
      ),
      /unsigned/,
    );
  });
});

describe("outflow budgets", () => {
  it("encodes set_outflow_budget and the budget views", () => {
    assert.deepEqual(
      decodedArguments(
        client.setOutflowBudget(4n, token, { windowLedgers: 17_280, maxAmount: 5_000n }),
      ),
      [scU64(4n), scAddress(token), scU32(17_280), scI128(5_000n)],
    );
    assert.deepEqual(decodedArguments(client.outflowBudget(4n, token)), [
      scU64(4n),
      scAddress(token),
    ]);
    assert.deepEqual(decodedArguments(client.outflowRemaining(4n, token)), [
      scU64(4n),
      scAddress(token),
    ]);
    // A zero cap clears the budget, so the window is irrelevant.
    assert.deepEqual(
      decodedArguments(client.setOutflowBudget(4n, token, { windowLedgers: 0, maxAmount: 0n })),
      [scU64(4n), scAddress(token), scU32(0), scI128(0n)],
    );
  });

  it("rejects budgets the contract would refuse", () => {
    for (const budget of [
      { windowLedgers: 10, maxAmount: -1n },
      { windowLedgers: 0, maxAmount: 1n },
      { windowLedgers: MAX_OUTFLOW_WINDOW_LEDGERS + 1, maxAmount: 1n },
      { windowLedgers: 1.5, maxAmount: 1n },
      { windowLedgers: 10, maxAmount: I128_MAX + 1n },
    ]) {
      assert.throws(() => client.setOutflowBudget(4n, token, budget), RangeError);
    }
    assert.throws(() => client.setOutflowBudget(0n, token, { windowLedgers: 1, maxAmount: 1n }));
    assert.throws(() => client.outflowRemaining(4n, treasury.replace(/^C/, "G")));
  });

  it("predicts window accounting like the contract", () => {
    const budget = { windowLedgers: 100, maxAmount: 300n };
    const usage = { windowStart: 1_000, spent: 250n };

    assert.deepEqual(evaluateOutflow(budget, usage, 1_050, 50n), {
      allowed: true,
      remaining: 50n,
      resetsAtLedger: 1_100,
    });
    assert.equal(evaluateOutflow(budget, usage, 1_050, 51n).allowed, false);
    // The window lapses exactly `windowLedgers` ledgers after it opened.
    assert.equal(evaluateOutflow(budget, usage, 1_099, 51n).allowed, false);
    assert.deepEqual(evaluateOutflow(budget, usage, 1_100, 300n), {
      allowed: true,
      remaining: 300n,
      resetsAtLedger: 1_200,
    });
    assert.deepEqual(evaluateOutflow(budget, undefined, 5, 301n), {
      allowed: false,
      remaining: 300n,
      resetsAtLedger: 105,
    });
    assert.throws(() => evaluateOutflow(budget, usage, 1_050, 0n), /positive/);
    assert.throws(
      () => evaluateOutflow({ windowLedgers: 1, maxAmount: 0n }, undefined, 1, 1n),
      /no outflow budget/,
    );
  });
});
