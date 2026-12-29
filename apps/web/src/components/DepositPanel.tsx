import { rpc } from "@stellar/stellar-sdk";
import { useState } from "react";
import { describePreflight, preflight } from "../lib/addresses.js";
import { DepositFlowError, prepareDeposit, submitDeposit } from "../lib/depositFlow.js";
import type { DepositMode } from "../lib/depositFlow.js";
import { parseAmount } from "../lib/indexer.js";
import { freighterWallet } from "../lib/wallet.js";
import type { WalletSession } from "../lib/wallet.js";

export function DepositPanel({ treasury, rpcUrl }: { treasury: string; rpcUrl: string }) {
  const [session, setSession] = useState<WalletSession>();
  const [token, setToken] = useState("");
  const [destination, setDestination] = useState("");
  const [amount, setAmount] = useState("");
  const [mode, setMode] = useState<DepositMode>("treasury");
  const [status, setStatus] = useState<string>();
  const [busy, setBusy] = useState(false);

  const check = treasury && destination.trim() ? preflight(treasury, destination) : undefined;

  async function run(action: () => Promise<void>) {
    setBusy(true);
    setStatus(undefined);
    try {
      await action();
    } catch (e) {
      const stage = e instanceof DepositFlowError ? `${e.stage}: ` : "";
      setStatus(`${stage}${(e as Error).message}`);
    } finally {
      setBusy(false);
    }
  }

  const send = () =>
    run(async () => {
      if (!session) throw new Error("Connect Freighter first");
      const server = new rpc.Server(rpcUrl);
      const prepared = await prepareDeposit(server, session, { treasury, token, destination, amount: parseAmount(amount), mode });
      const receipt = await submitDeposit(server, freighterWallet, session, prepared);
      setStatus(`Confirmed in ledger ${receipt.ledger}: ${receipt.hash}`);
    });

  return (
    <section aria-labelledby="dep-h">
      <h2 id="dep-h">Deposit</h2>
      <button type="button" disabled={busy} onClick={() => void run(async () => setSession(await freighterWallet.connect()))}>
        {session ? `Connected ${session.address.slice(0, 6)}…` : "Connect Freighter"}
      </button>
      <label>Token contract<input value={token} onChange={(e) => setToken(e.target.value)} placeholder="C..." /></label>
      <label>Destination<input value={destination} onChange={(e) => setDestination(e.target.value)} placeholder="W..." /></label>
      {check && <p role={check.ok ? "status" : "alert"}>{describePreflight(check)}</p>}
      <label>Amount<input value={amount} onChange={(e) => setAmount(e.target.value)} inputMode="decimal" /></label>
      <label>
        Method
        <select value={mode} onChange={(e) => setMode(e.target.value as DepositMode)}>
          <option value="treasury">Treasury deposit()</option>
          <option value="direct">Direct token transfer</option>
        </select>
      </label>
      <button type="button" disabled={busy || !session || !check?.ok} onClick={() => void send()}>Sign and send</button>
      {status && <p role="status">{status}</p>}
    </section>
  );
}
