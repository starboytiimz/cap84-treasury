import { useState } from "react";
import { generateDepositAddresses } from "../lib/addresses.js";
import { toCsv } from "../lib/csv.js";

export function DepositGenerator({ treasury }: { treasury: string }) {
  const [startId, setStartId] = useState("1");
  const [count, setCount] = useState("10");
  let rows: readonly { id: bigint; muxedAddress: string }[] = [];
  let error: string | undefined;
  if (treasury) {
    try {
      rows = generateDepositAddresses({ contract: treasury, startId, count });
    } catch (e) {
      error = (e as Error).message;
    }
  }

  return (
    <section aria-labelledby="gen-h">
      <h2 id="gen-h">Deposit address generator</h2>
      <div className="row">
        <label>First id<input value={startId} onChange={(e) => setStartId(e.target.value)} inputMode="numeric" /></label>
        <label>Count<input value={count} onChange={(e) => setCount(e.target.value)} inputMode="numeric" /></label>
        <button
          type="button"
          disabled={rows.length === 0}
          onClick={() => void navigator.clipboard.writeText(toCsv(rows))}
        >
          Copy CSV
        </button>
      </div>
      {error && <p role="alert">{error}</p>}
      <table>
        <thead><tr><th>Id</th><th>Deposit address</th></tr></thead>
        <tbody>
          {rows.map((row) => (
            <tr key={row.id.toString()}><td>{row.id.toString()}</td><td className="mono">{row.muxedAddress}</td></tr>
          ))}
        </tbody>
      </table>
    </section>
  );
}
