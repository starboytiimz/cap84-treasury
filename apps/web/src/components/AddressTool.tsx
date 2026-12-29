import { useMemo, useState } from "react";
import { decodeAddress, encodeDepositAddress } from "../lib/addresses.js";

function attempt<T>(run: () => T): { value?: T; error?: string } {
  try {
    return { value: run() };
  } catch (error) {
    return { error: (error as Error).message };
  }
}

export function AddressTool({ treasury }: { treasury: string }) {
  const [id, setId] = useState("1");
  const [pasted, setPasted] = useState("");
  const encoded = useMemo(() => (treasury ? attempt(() => encodeDepositAddress(treasury, id)) : {}), [treasury, id]);
  const decoded = useMemo(() => (pasted.trim() ? decodeAddress(pasted) : undefined), [pasted]);

  return (
    <section aria-labelledby="addr-h">
      <h2 id="addr-h">Address codec</h2>
      <label>
        Sub-account id
        <input value={id} onChange={(e) => setId(e.target.value)} inputMode="numeric" />
      </label>
      {encoded.value && <output className="mono" aria-label="Encoded W address">{encoded.value}</output>}
      {encoded.error && <p role="alert">{encoded.error}</p>}
      {!treasury && <p>Set a treasury contract above to encode addresses.</p>}

      <label>
        Decode an address
        <input value={pasted} onChange={(e) => setPasted(e.target.value)} placeholder="W..." />
      </label>
      {decoded?.ok && decoded.kind === "muxedContract" && (
        <dl>
          <dt>Contract</dt><dd className="mono">{decoded.contract}</dd>
          <dt>Sub-account id</dt><dd>{decoded.id.toString()}</dd>
        </dl>
      )}
      {decoded?.ok && decoded.kind !== "muxedContract" && <p>Plain {decoded.kind} address; it carries no routing id.</p>}
      {decoded && !decoded.ok && <p role="alert">{decoded.message}</p>}
    </section>
  );
}
