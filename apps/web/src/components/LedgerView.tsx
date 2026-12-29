import { useCallback, useEffect, useState } from "react";
import { formatAmount, IndexerClient } from "../lib/indexer.js";
import type { LedgerAccount, LedgerEvent } from "../lib/indexer.js";

export function LedgerView({ indexerUrl }: { indexerUrl: string }) {
  const [accounts, setAccounts] = useState<LedgerAccount[]>([]);
  const [selected, setSelected] = useState<string>();
  const [events, setEvents] = useState<LedgerEvent[]>([]);
  const [error, setError] = useState<string>();
  const [loading, setLoading] = useState(false);

  const refresh = useCallback(async () => {
    setLoading(true);
    setError(undefined);
    try {
      const client = new IndexerClient(indexerUrl);
      setAccounts(await client.allAccounts());
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setLoading(false);
    }
  }, [indexerUrl]);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  useEffect(() => {
    if (!selected) return;
    let cancelled = false;
    new IndexerClient(indexerUrl)
      .accountEvents(selected)
      .then((list) => !cancelled && setEvents(list))
      .catch((e: Error) => !cancelled && setError(e.message));
    return () => {
      cancelled = true;
    };
  }, [indexerUrl, selected]);

  return (
    <section aria-labelledby="ledger-h">
      <h2 id="ledger-h">Sub-account ledger</h2>
      <button type="button" onClick={() => void refresh()} disabled={loading}>{loading ? "Loading…" : "Refresh"}</button>
      {error && <p role="alert">{error}</p>}
      <table>
        <thead><tr><th>Id</th><th>Label</th><th>Status</th><th>Balances</th></tr></thead>
        <tbody>
          {accounts.map((a) => (
            <tr key={a.accountId} aria-selected={a.accountId === selected}>
              <td><button type="button" onClick={() => setSelected(a.accountId)}>{a.accountId}</button></td>
              <td>{a.label ?? "—"}</td>
              <td>{a.status ?? "Unknown"}</td>
              <td>{a.balances.length === 0 ? "—" : a.balances.map((b) => (
                <div key={b.token} className="mono">{formatAmount(b.balance)} {b.token.slice(0, 6)}…</div>
              ))}</td>
            </tr>
          ))}
        </tbody>
      </table>
      {selected && (
        <ol aria-label={`Events for account ${selected}`}>
          {events.map((e) => <li key={e.id}><span className="mono">{e.id}</span> {e.name}</li>)}
        </ol>
      )}
    </section>
  );
}
